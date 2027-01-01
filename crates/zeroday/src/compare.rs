//! Compares a scan with an earlier commit, to tell new issues from old ones.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use zeroday_triage::Status;

use crate::git::Commit;
use crate::issue::Issue;
use crate::problem::Problem;
use crate::rule::Rule;
use crate::scan::{Found, NewSince, Options, Report, Version};
use crate::seen::Seen;
use crate::source::Source;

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

/// What a scan of an earlier commit found, of the issues that there are now.
#[derive(Default)]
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
                Status::Dismissed | Status::Unlikely | Status::Ignored => {
                    known.status == issue.status
                }
            }
    }

    /// Remembers what a scan found. What it cost and could not do goes to the report.
    fn of(earlier: Report, commit: &Commit, report: &mut Report) -> Self {
        report.questions.asked += earlier.questions.asked;
        report.questions.cost += earlier.questions.cost;
        if report.questions.failure.is_none() {
            report.questions.failure = earlier.questions.failure;
        }
        if earlier.rule_crashed {
            report.problems.push(Problem::anywhere(format!(
                "a rule crashed on the commit {}, so old issues can look new",
                commit.hash
            )));
        }
        report.problems.sort();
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

    /// Whether it had the same comment about the same code. What the AI model says does not
    /// count, because somebody already decided.
    fn ignores(&self, issue: &Issue) -> bool {
        let known = self.issues.get(&issue.id);
        known.is_some_and(|known| {
            known.status == Status::Ignored
                && known.comment == issue.comment
                && known.seen.is_same_code(&issue.seen)
        })
    }

    /// Says which issues of a report this one does not have.
    fn mark_new(&self, commit: &Commit, report: &mut Report) {
        let mut new = NewSince {
            commit: commit.hash.clone(),
            issues: 0,
            dropped: report.dropped.saturating_sub(self.dropped),
        };
        for issue in &mut report.issues {
            // A comment that nobody approved yet is news too.
            let is_waiting = issue.comment.is_some() && issue.status != Status::Ignored;
            let is_new = is_waiting || !self.has(issue);
            issue.is_new = Some(is_new);
            new.issues += usize::from(is_new && !issue.status.is_settled());
        }
        if self.dropped > 0 {
            report.problems.push(Problem::anywhere(format!(
                "a rule found too much in the commit {} too, so new issues can be among those that \
                 were dropped",
                commit.hash
            )));
            report.problems.sort();
        }
        report.new_since = Some(new);
    }
}

/// Runs every rule, and marks what is new since the earlier commits.
pub fn scan_since<'c>(
    source: &dyn Source,
    rules: &[Rule],
    options: &Options,
    commits: &'c Commits,
) -> Result<Report> {
    let version = Version::read(source, options.indexes, options.libraries)?;
    let new_since = commits.new_since.as_ref();
    // Often both are the same, and one scan is enough.
    let approved_in = commits.approved_in.as_ref();
    let is_same = |commit: &&Commit| new_since.is_some_and(|other| other.hash == commit.hash);
    // An earlier commit can have a way that is longer than what we show, so both need
    // all of them.
    let every_way = new_since.is_some() || approved_in.is_some();
    let mut found = version.find(rules, options, every_way);

    // This only fails if there was nothing to scan yet. Then all issues are new.
    let read = |commit: &'c Commit| Version::read(commit, &[], options.libraries).ok();
    let old = new_since.filter(|_| !found.is_empty()).and_then(read);
    let old = old.as_ref().map(|old| old.find(rules, options, true));
    // Nobody approved a way that is new, whatever is known about the shorter ones.
    let approved = approved_in.filter(|commit| !is_same(commit) && found.has_extra());
    let approved_version = approved.map(read);
    let approved_version = approved_version.as_ref();
    let approved = approved_version.map(|version| {
        let version = version.as_ref();
        version.map(|version| version.find(rules, options, true))
    });
    let mut older = Vec::from_iter(new_since.map(|_| old.as_ref()));
    older.extend(approved.as_ref().map(Option::as_ref));
    found.keep_shown(&older);
    let mut report = found.judge();

    let issues = report.issues.iter();
    let ids: HashSet<String> = issues.map(|issue| issue.id.clone()).collect();
    let judge = |mut found: Found| {
        found.keep(|id, _| ids.contains(id));
        found.judge()
    };
    let old = new_since.map(|commit| {
        let old = old.map(judge);
        let old = old.map(|old| Earlier::of(old, commit, &mut report));
        (commit, old.unwrap_or_default())
    });
    let has_comments = report.issues.iter().any(|issue| issue.comment.is_some());
    if let Some(commit) = approved_in.filter(|_| has_comments) {
        let version;
        let other;
        let known = match &old {
            Some((_, old)) if is_same(&commit) => old,
            _ => {
                let found = match approved {
                    Some(found) => found,
                    None => {
                        version = read(commit);
                        version.as_ref().map(|old| old.find(rules, options, true))
                    }
                };
                let judged = found.map(judge);
                let earlier = judged.map(|old| Earlier::of(old, commit, &mut report));
                other = earlier.unwrap_or_default();
                &other
            }
        };
        for issue in &mut report.issues {
            if issue.comment.is_some() && !known.ignores(issue) {
                issue.status = issue.own_status;
            }
        }
    }
    if let Some((commit, old)) = old {
        old.mark_new(commit, &mut report);
        if !options.indexes.is_empty() {
            report.problems.push(Problem::anywhere(format!(
                "there is no index for the commit {}, so old issues can look new, and new ones \
                 old",
                commit.hash
            )));
            report.problems.sort();
        }
    }
    Ok(report)
}
