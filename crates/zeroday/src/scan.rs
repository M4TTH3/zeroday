//! Reads the project and runs the rules on it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Mutex;

use anyhow::{Result, bail};
use rayon::prelude::*;
use serde::Serialize;
use zeroday_ast::{Project, Tree};
use zeroday_sdk::{Plugin, Texts};

use crate::issue::{Issue, Status, give_ids};
use crate::{engine, files, packages};

/// Everything one scan found.
pub struct Report {
    pub files_scanned: usize,
    pub issues: Vec<Issue>,
    pub problems: Vec<Problem>,
    /// Findings that were left out because they are in test code.
    pub skipped_in_tests: usize,
    /// Whether a rule crashed. The results are then not complete.
    pub rule_crashed: bool,
}

/// Something that was not fully checked.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Problem {
    pub path: String,
    pub what: String,
}

impl Report {
    /// How many issues have each status.
    pub fn counts(&self) -> BTreeMap<Status, usize> {
        let mut counts = BTreeMap::from(Status::ALL.map(|status| (status, 0)));
        for issue in &self.issues {
            *counts.entry(issue.status).or_default() += 1;
        }
        counts
    }
}

pub fn scan(root: &Path, rules: &[Box<dyn Plugin>]) -> Result<Report> {
    let found = files::find(root)?;
    let mut problems = found.problems;
    let texts = DiskTexts {
        root,
        paths: found.files,
        problems: Mutex::default(),
    };

    let (rust, other): (Vec<&String>, _) = texts.paths.iter().partition(|p| files::is_rust(p));
    let results: Vec<_> = rust
        .into_par_iter()
        .filter_map(|path| read_rust(root, path))
        .collect();
    let mut trees = Vec::new();
    for (path, result) in results {
        let unread = match result {
            Ok(tree) => {
                let unread = engine::describe_unread(&tree);
                trees.push((path.clone(), tree));
                unread
            }
            Err(what) => vec![what],
        };
        let path = &path;
        problems.extend(unread.into_iter().map(|what| Problem {
            path: path.clone(),
            what,
        }));
    }
    let files_scanned = trees.len();
    if files_scanned == 0 {
        bail!("{}", nothing_to_scan(root, &problems));
    }

    let packages = packages::find(other.into_iter(), |path| texts.read(path));
    let project = Project::new(trees, packages);
    let outcome = engine::run_rules(rules, &project, &texts);
    problems.extend(texts.problems.into_inner().unwrap_or_default());
    let rule_crashed = !outcome.crashes.is_empty();
    problems.extend(outcome.problems);
    problems.extend(outcome.crashes);
    problems.sort();
    Ok(Report {
        files_scanned,
        issues: give_ids(rules, outcome.findings),
        problems,
        skipped_in_tests: outcome.skipped_in_tests,
        rule_crashed,
    })
}

fn nothing_to_scan(root: &Path, problems: &[Problem]) -> String {
    let mut text = format!("no Rust files to scan in {}", root.display());
    for problem in problems.iter().take(5) {
        text += &format!("\n  {} {}", problem.path, problem.what);
    }
    text
}

/// Gives `None` for a file that was deleted.
fn read_rust(root: &Path, path: &str) -> Option<(String, Result<Tree, String>)> {
    /// Parsing takes about 90 times the size of a file in memory, so only one
    /// big file is parsed at a time.
    const BIG: usize = 512 * 1024;
    static ONE_BIG_FILE: Mutex<()> = Mutex::new(());

    let text = files::read(root, path)
        .transpose()?
        .and_then(|bytes| String::from_utf8(bytes).map_err(|_| "is not valid text".to_owned()));
    let tree = text.map(|text| {
        let _alone = (text.len() > BIG).then(|| ONE_BIG_FILE.lock());
        zeroday_rust::read(text)
    });
    Some((path.to_owned(), tree))
}

/// Reads files when a rule asks for their text.
struct DiskTexts<'a> {
    root: &'a Path,
    paths: Vec<String>,
    problems: Mutex<BTreeSet<Problem>>,
}

impl Texts for DiskTexts<'_> {
    fn paths(&self) -> &[String] {
        &self.paths
    }

    fn read(&self, path: &str) -> Option<String> {
        match files::read(self.root, path) {
            // A file with a few odd bytes is still searched.
            Ok(bytes) => Some(String::from_utf8_lossy(&bytes?).into_owned()),
            Err(what) => {
                let path = path.to_owned();
                let mut problems = self.problems.lock().ok()?;
                problems.insert(Problem { path, what });
                None
            }
        }
    }
}
