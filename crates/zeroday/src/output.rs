//! Writes the results.
//!
//! Old results are removed first and the manifest is written last, so a scan
//! that was stopped halfway never looks finished.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;
use zeroday_triage::Status;

use crate::group::Group;
use crate::index::Used;
use crate::issue::is_id;
use crate::libraries::LibraryInfo;
use crate::problem::Problem;
use crate::sarif::sarif;
use crate::scan::{NewSince, Questions, Report, RuleInfo};

/// Goes up when a change would break programs that read the output.
const FORMAT: u32 = 1;

/// The manifest while it is being written. A name nobody else uses, because we
/// delete an old one.
const UNFINISHED: &str = ".zeroday-unfinished.json";

/// The issues for GitHub and for editors.
const SARIF: &str = "zeroday.sarif";

/// A folder that is ready for new results.
pub struct OutputFolder {
    root: PathBuf,
}

#[derive(Serialize)]
struct Manifest<'a> {
    format: u32,
    files_scanned: usize,
    lines_scanned: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    index: Option<Used>,
    strict: bool,
    rule_crashed: bool,
    counts: BTreeMap<Status, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    new_since: Option<&'a NewSince>,
    dropped: usize,
    skipped_in_tests: usize,
    questions: &'a Questions,
    rules: &'a [RuleInfo],
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    libraries: &'a [LibraryInfo],
    groups: &'a [Group],
    issues: Vec<&'a str>,
    problems: &'a [Problem],
}

impl OutputFolder {
    /// Creates the folder, or removes the results of the last scan from it.
    /// Files that zeroday did not write are never touched.
    ///
    /// `repo` has the code we do not trust. A link in it could lead us to change
    /// files somewhere else.
    pub fn prepare(root: &Path, repo: &Path) -> Result<Self> {
        if let Some(link) = link_in(root, repo)? {
            bail!(
                "cannot use {} for the results, because {} is a link in the repo",
                root.display(),
                link.display()
            );
        }
        let output = OutputFolder {
            root: root.to_owned(),
        };
        output
            .clear()
            .with_context(|| format!("cannot use {} for the results", root.display()))?;
        Ok(output)
    }

    fn clear(&self) -> Result<()> {
        fs::create_dir_all(&self.root)?;

        let manifest = self.manifest();
        if exists(&manifest)? {
            if !is_our_manifest(&manifest) {
                bail!("it has a manifest.json that zeroday did not write");
            }
            fs::remove_file(manifest)?;
        }
        let sarif = self.root.join(SARIF);
        if exists(&sarif)? {
            fs::remove_file(sarif)?;
        }

        let issues = self.issues();
        if !exists(&issues)? {
            fs::create_dir(&issues)?;
        }
        // A link could lead us to delete files somewhere else.
        if !fs::symlink_metadata(&issues)?.is_dir() {
            bail!("its issues folder is a link or a file");
        }
        for entry in fs::read_dir(issues)? {
            let path = entry?.path();
            if is_issue_file(&path) {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    /// Writes one file for each issue, one with all of them, then the manifest.
    /// `prefix` is for [`sarif`].
    pub fn write(&self, report: &Report, prefix: &str) -> Result<()> {
        for issue in &report.issues {
            let path = self.issues().join(format!("{}.json", issue.id));
            write_new(&path, issue)?;
        }
        write_new(&self.root.join(SARIF), &sarif(report, prefix))?;

        let manifest = Manifest {
            format: FORMAT,
            files_scanned: report.files_scanned,
            lines_scanned: report.lines_scanned,
            index: report.index,
            strict: report.strict,
            rule_crashed: report.rule_crashed,
            counts: report.counts(),
            new_since: report.new_since.as_ref(),
            dropped: report.dropped,
            skipped_in_tests: report.skipped_in_tests,
            questions: &report.questions,
            rules: &report.rules,
            libraries: &report.libraries,
            groups: &report.groups,
            issues: report.issues.iter().map(|issue| &*issue.id).collect(),
            problems: &report.problems,
        };
        let unfinished = self.root.join(UNFINISHED);
        if exists(&unfinished)? {
            fs::remove_file(&unfinished)?;
        }
        write_new(&unfinished, &manifest)?;
        fs::rename(unfinished, self.manifest())?;
        Ok(())
    }

    fn manifest(&self) -> PathBuf {
        self.root.join("manifest.json")
    }

    fn issues(&self) -> PathBuf {
        self.root.join("issues")
    }
}

/// Whether anything is there, including a link that leads nowhere.
fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Finds a link in the repo on the way to `path`.
fn link_in(path: &Path, repo: &Path) -> Result<Option<PathBuf>> {
    let path = std::path::absolute(path)?;
    let mut parts: Vec<&Path> = path.ancestors().collect();
    parts.reverse();
    let is_link = |part: &&Path| {
        let folder = part.parent().and_then(|parent| parent.canonicalize().ok());
        part.is_symlink() && folder.is_some_and(|folder| folder.starts_with(repo))
    };
    Ok(parts.into_iter().find(is_link).map(Path::to_owned))
}

fn is_our_manifest(path: &Path) -> bool {
    /// Far more than any scan writes.
    const MAX_SIZE: u64 = 1024 * 1024 * 1024;

    // A link could lead to something endless, such as `/dev/zero`.
    let is_normal = fs::symlink_metadata(path).is_ok_and(|d| d.is_file() && d.len() < MAX_SIZE);
    if !is_normal {
        return false;
    }
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    let json: Value = serde_json::from_str(&text).unwrap_or_default();
    json["format"].is_u64() && json["files_scanned"].is_u64()
}

fn is_issue_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "json")
        && path.file_stem().and_then(|s| s.to_str()).is_some_and(is_id)
}

/// Writes JSON to a file that must not exist yet, so nothing is ever replaced.
fn write_new(path: &Path, content: &impl Serialize) -> Result<()> {
    let mut json = serde_json::to_string_pretty(content)?;
    json.push('\n');
    File::create_new(path)
        .and_then(|mut file| file.write_all(json.as_bytes()))
        .with_context(|| format!("cannot write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_issue_files_are_recognised() {
        let id = "unwrap-8c1e0f5a2b478c1e0f5a2b478c1e0f5a";
        assert!(is_issue_file(Path::new(&format!("issues/{id}.json"))));
        assert!(!is_issue_file(Path::new(&format!("issues/{id}.txt"))));
        for name in ["package.json", "backup-202612271530.json"] {
            assert!(!is_issue_file(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn a_manifest_is_only_ours_with_our_fields() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("manifest.json");
        for (text, ours) in [
            (r#"{ "format": 1, "files_scanned": 2 }"#, true),
            (r#"{ "format": 1 }"#, false),
            ("not json", false),
        ] {
            fs::write(&path, text).unwrap();
            assert_eq!(is_our_manifest(&path), ours, "{text}");
        }
    }

    #[test]
    fn a_file_is_never_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.json");
        write_new(&path, &1).unwrap();
        assert!(write_new(&path, &2).is_err());
    }
}
