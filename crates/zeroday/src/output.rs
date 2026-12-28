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

use crate::issue::is_id;
use crate::scan::{Problem, Report};

/// Goes up when a change would break programs that read the output.
const FORMAT: u32 = 1;

/// A folder that is ready for new results.
pub struct OutputFolder {
    root: PathBuf,
}

#[derive(Serialize)]
struct Manifest<'a> {
    format: u32,
    files_scanned: usize,
    counts: BTreeMap<&'static str, usize>,
    issues: Vec<&'a str>,
    problems: &'a [Problem],
}

impl OutputFolder {
    /// Creates the folder, or removes the results of the last scan from it.
    /// Files that zeroday did not write are never touched.
    pub fn prepare(root: &Path) -> Result<Self> {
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

    /// Writes one file for each issue, then the manifest.
    pub fn write(&self, report: &Report) -> Result<()> {
        for issue in &report.issues {
            let path = self.issues().join(format!("{}.json", issue.id));
            write_new(&path, issue)?;
        }

        let manifest = Manifest {
            format: FORMAT,
            files_scanned: report.files_scanned,
            counts: report
                .counts()
                .map(|(status, number)| (status.name(), number))
                .into(),
            issues: report.issues.iter().map(|issue| &*issue.id).collect(),
            problems: &report.problems,
        };
        let unfinished = self.root.join("manifest.json.tmp");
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

fn is_our_manifest(path: &Path) -> bool {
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
        assert!(is_issue_file(Path::new("issues/unwrap-8c1e0f5a2b47.json")));
        assert!(!is_issue_file(Path::new("issues/unwrap-8c1e0f5a2b47.txt")));
        assert!(!is_issue_file(Path::new("issues/package.json")));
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
