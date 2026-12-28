//! Reads every file and runs the checks.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Result, bail};
use rayon::prelude::*;
use serde::Serialize;
use zeroday_rust::RustFile;

use crate::files;
use crate::issue::{Finding, Issue, Status, give_ids};

/// Bigger files are skipped, and listed as a problem.
const MAX_FILE_SIZE: u64 = 10 * 1024 * 1024;

/// Everything one scan found.
pub struct Report {
    pub files_scanned: usize,
    pub issues: Vec<Issue>,
    pub problems: Vec<Problem>,
}

/// Something that was not fully checked.
#[derive(Debug, Serialize, PartialEq)]
pub struct Problem {
    pub path: String,
    pub what: String,
}

impl Report {
    /// How many issues have each status, including the ones with none.
    pub fn counts(&self) -> [(Status, usize); 4] {
        Status::ALL.map(|status| {
            let issues = self.issues.iter().filter(|issue| issue.status == status);
            (status, issues.count())
        })
    }
}

/// Scans every Rust file in a folder.
pub fn scan(root: &Path) -> Result<Report> {
    let found = files::find(root)?;
    if found.rust_files.is_empty() {
        bail!(
            "no Rust files in {}. Files that git ignores do not count",
            root.display()
        );
    }

    let results: Vec<FileResult> = found
        .rust_files
        .par_iter()
        .map(|path| scan_file(root, path))
        .collect();

    let mut findings = Vec::new();
    let mut report = Report {
        files_scanned: 0,
        issues: Vec::new(),
        problems: found
            .nested_repos
            .iter()
            .map(|path| problem(path, "is a separate git repo, so scan it on its own"))
            .collect(),
    };
    for result in results {
        report.files_scanned += usize::from(result.scanned);
        findings.extend(result.findings);
        report.problems.extend(result.problem);
    }
    report.issues = give_ids(findings);
    Ok(report)
}

#[derive(Default)]
struct FileResult {
    scanned: bool,
    findings: Vec<Finding>,
    problem: Option<Problem>,
}

fn scan_file(root: &Path, path: &Path) -> FileResult {
    let skipped = |what: &str| FileResult {
        problem: Some(problem(path, what)),
        ..FileResult::default()
    };
    let text = match read(&root.join(path)) {
        Ok(Some(text)) => text,
        Ok(None) => return FileResult::default(),
        Err(what) => return skipped(&what),
    };
    let Ok(file) = RustFile::parse(text) else {
        return skipped("is nested too deeply to read");
    };
    let broken = file.broken_lines();
    FileResult {
        scanned: true,
        findings: find_unwrap(path, &file),
        problem: (!broken.is_empty()).then(|| problem(path, &describe(&broken))),
    }
}

/// Reads a file. Gives `None` if git still lists it but it was deleted.
fn read(path: &Path) -> Result<Option<String>, String> {
    let data = match fs::symlink_metadata(path) {
        Ok(data) => data,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("could not be opened: {error}")),
    };
    if data.is_symlink() {
        // It could point to a private file outside the repo.
        return Err("is a link, and links are not followed".into());
    }
    if !data.is_file() {
        return Err("is not a normal file".into());
    }
    if data.len() > MAX_FILE_SIZE {
        return Err("is larger than 10 MB".into());
    }
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) => Err(format!("could not be read: {error}")),
    }
}

/// The one built in check. Rules replace it in Stage 2.
fn find_unwrap(path: &Path, file: &RustFile) -> Vec<Finding> {
    let calls = file.method_calls("unwrap").into_iter();
    calls
        .map(|call| Finding {
            rule: "unwrap",
            message: "unwrap crashes the program when there is no value",
            path: name(path),
            line: call.line,
            function: call.inside,
            code: call.code,
            tokens: call.tokens,
            status: Status::Open,
        })
        .collect()
}

fn describe(broken: &[(usize, usize)]) -> String {
    const SHOWN: usize = 5;
    let mut places: Vec<String> = broken
        .iter()
        .take(SHOWN)
        .map(|(first, last)| match first == last {
            true => format!("line {first}"),
            false => format!("lines {first} to {last}"),
        })
        .collect();
    if broken.len() > SHOWN {
        places.push(format!("{} more places", broken.len() - SHOWN));
    }
    format!("could not read {}", places.join(", "))
}

fn problem(path: &Path, what: &str) -> Problem {
    Problem {
        path: name(path),
        what: what.to_owned(),
    }
}

/// A path as text, with `/` on every system so that IDs are the same everywhere.
fn name(path: &Path) -> String {
    let parts: Vec<_> = path.iter().map(|part| part.to_string_lossy()).collect();
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_lines_read_like_words() {
        assert_eq!(
            describe(&[(4, 4), (10, 12)]),
            "could not read line 4, lines 10 to 12"
        );
        let many: Vec<_> = (1..=7).map(|line| (line * 10, line * 10)).collect();
        assert!(describe(&many).ends_with("line 50, 2 more places"));
    }

    #[test]
    fn a_file_that_is_not_text_is_a_problem() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("a.rs"), [0xff, 0xfe]).unwrap();
        let result = scan_file(folder.path(), Path::new("a.rs"));
        assert!(!result.scanned);
        assert!(result.problem.is_some());
    }

    #[test]
    fn a_file_that_is_nested_too_deeply_is_a_problem() {
        let folder = tempfile::tempdir().unwrap();
        let nested = format!("{}{}", "mod a {".repeat(2_000), "}".repeat(2_000));
        fs::write(folder.path().join("a.rs"), nested).unwrap();
        let result = scan_file(folder.path(), Path::new("a.rs"));
        assert!(!result.scanned);
        assert!(result.problem.unwrap().what.contains("too deeply"));
    }

    #[test]
    fn a_missing_file_is_not_a_problem() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(read(&folder.path().join("a.rs")), Ok(None));
    }

    #[test]
    fn a_huge_file_is_a_problem() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.rs");
        fs::File::create(&path)
            .unwrap()
            .set_len(MAX_FILE_SIZE + 1)
            .unwrap();
        assert_eq!(read(&path), Err("is larger than 10 MB".into()));
    }
}
