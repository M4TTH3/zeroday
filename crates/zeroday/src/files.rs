//! Finds the files to scan.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

/// Every Rust file in a folder, plus nested git repos, which are not scanned.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    /// Paths of `.rs` files, relative to the folder and sorted.
    pub rust_files: Vec<PathBuf>,
    /// Paths of git repos inside this one.
    pub nested_repos: Vec<PathBuf>,
}

/// Lists the Rust files in a folder.
///
/// In a git repo this is every file git tracks, plus new files it does not
/// ignore. A tracked file counts even if `.gitignore` names it, so nobody can
/// hide code that way.
pub fn find(root: &Path) -> Result<Found> {
    // Looking for `.git` ourselves means a git error is never mistaken for
    // "this is not a repo".
    let in_git = root.ancestors().any(|folder| folder.join(".git").exists());
    let mut paths = if in_git { ask_git(root)? } else { walk(root)? };

    let mut found = Found::default();
    paths.retain(|path| !path.as_os_str().is_empty());
    for path in paths {
        if path.extension().is_some_and(|e| e == "rs") {
            found.rust_files.push(path);
        } else if in_git && is_real_folder(&root.join(&path)) {
            found.nested_repos.push(path);
        }
    }
    Ok(found)
}

fn ask_git(root: &Path) -> Result<BTreeSet<PathBuf>> {
    let output = Command::new("git")
        // The scanned repo's settings could name a program to run here.
        .args(["-c", "core.fsmonitor=false"])
        .arg("-C")
        .arg(root)
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        // Set when we run from a git hook, where they may point to another repo.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .context("cannot run git, which lists the files to scan")?;
    if !output.status.success() {
        bail!(
            "git could not list the files: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout.split(|&b| b == 0).map(path_from).collect())
}

#[cfg(unix)]
fn path_from(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::OsStr::from_bytes(bytes).into()
}

#[cfg(not(unix))]
fn path_from(bytes: &[u8]) -> PathBuf {
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// Lists files without git. Skips hidden folders and build output.
fn walk(root: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut files = BTreeSet::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        let entries =
            fs::read_dir(&folder).with_context(|| format!("cannot open {}", folder.display()))?;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if !entry.file_type()?.is_dir() {
                files.insert(path.strip_prefix(root)?.to_owned());
            } else if !is_hidden(&path) && !path.join("CACHEDIR.TAG").exists() {
                folders.push(path);
            }
        }
    }
    Ok(files)
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"."))
}

fn is_real_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|data| data.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_skips_hidden_folders_and_build_output() {
        let root = tempfile::tempdir().unwrap();
        for path in ["a.rs", "src/b.rs", ".hidden/c.rs", "target/d.rs"] {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        fs::write(root.path().join("target/CACHEDIR.TAG"), "").unwrap();

        let files: Vec<_> = walk(root.path()).unwrap().into_iter().collect();
        assert_eq!(files, [Path::new("a.rs"), Path::new("src/b.rs")]);
    }

    #[test]
    fn a_git_error_is_not_hidden() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join(".git"), "not a repo").unwrap();
        fs::write(root.path().join("a.rs"), "").unwrap();
        assert!(find(root.path()).is_err());
    }
}
