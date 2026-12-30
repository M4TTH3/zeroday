//! Finds and reads the files of a project.
//!
//! The project may come from a stranger, so nothing in it is trusted. Nothing
//! outside the folder is read, and anything skipped is listed as a problem. The only
//! exception is a file that you name yourself.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};

use crate::git;
use crate::problem::Problem;
use crate::source::{
    LINK, MAX_FILE_SIZE, NESTED_REPO, ODD_NAME, Source, TOO_BIG, copied_libraries, is_in, is_rust,
    left_out, name_of, path_from,
};

/// The files of a project.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    /// Paths relative to the folder, sorted, with `/` between folders.
    pub files: Vec<String>,
    /// What was skipped.
    pub problems: Vec<Problem>,
}

/// Something in the folder, with what git says about it.
type Entries = BTreeMap<PathBuf, char>;

/// The letter git uses for files that a sparse checkout left out.
const LEFT_OUT: char = 'S';

/// Lists the files in a folder.
///
/// In a git repo this is every file git tracks, plus new files it does not
/// ignore. A tracked file counts even if `.gitignore` names it, so nobody can
/// hide code that way.
pub fn find(root: &Path) -> Result<Found> {
    let mut found = Found::default();
    // Looking for `.git` ourselves means a git error is never mistaken for
    // "this is not a repo".
    let in_git = root.ancestors().any(|folder| folder.join(".git").exists());
    let entries = match in_git {
        true => ask_git(root, &mut found.problems)?,
        false => walk(root, &mut found.problems)?,
    };
    for (path, tag) in entries {
        match look_at(root, &path, tag) {
            Entry::File(path) => found.files.push(path),
            Entry::Skipped(what) => found.problems.push(Problem {
                path: name_of(&path),
                what: what.to_owned(),
            }),
            Entry::Nothing => {}
        }
    }
    let copied = copied_libraries(found.files.iter().map(String::as_str));
    found.files.retain(|path| !is_in(path, &copied));
    found.problems.extend(left_out(copied));
    Ok(found)
}

/// The repo a folder is in. That is the outermost one, since a repo can be part
/// of another. A repo in the home folder does not count, because everything the
/// user has is in there.
pub fn repo_around(folder: &Path) -> Option<&Path> {
    let home = std::env::home_dir();
    let folders = folder.ancestors();
    folders
        .take_while(|folder| Some(*folder) != home.as_deref())
        .filter(|folder| fs::symlink_metadata(folder.join(".git")).is_ok())
        .last()
}

/// A folder on disk.
pub struct Folder<'a> {
    pub root: &'a Path,
    pub found: Found,
}

impl Source for Folder<'_> {
    fn paths(&self) -> &[String] {
        &self.found.files
    }

    fn skipped(&self) -> &[Problem] {
        &self.found.problems
    }

    fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        read(self.root, path)
    }
}

/// Reads a file. Gives `None` if it was deleted.
fn read(root: &Path, path: &str) -> Result<Option<Vec<u8>>, String> {
    let full = root.join(path);
    let failed = |error: std::io::Error| format!("could not be read: {error}");
    let data = match fs::symlink_metadata(&full) {
        Ok(data) => data,
        Err(error) if is_missing(&error) => return Ok(None),
        Err(error) => return Err(failed(error)),
    };
    // A link could lead to a private file outside of the project.
    let folder = full.parent().unwrap_or(root);
    if data.is_symlink() || folder.canonicalize().map_err(failed)? != folder {
        return Err(LINK.into());
    }
    if !data.is_file() {
        return Err("is not a normal file".into());
    }
    let mut bytes = Vec::new();
    File::open(&full)
        .and_then(|file| file.take(MAX_FILE_SIZE + 1).read_to_end(&mut bytes))
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_FILE_SIZE {
        return Err(TOO_BIG.into());
    }
    Ok(Some(bytes))
}

enum Entry {
    File(String),
    Skipped(&'static str),
    Nothing,
}

fn look_at(root: &Path, path: &Path, tag: char) -> Entry {
    let Some(name) = path.to_str() else {
        return Entry::Skipped(ODD_NAME);
    };
    // A damaged git index can name files outside of the repo.
    let is_normal = |part| matches!(part, Component::Normal(_));
    if !path.components().all(is_normal) {
        return Entry::Skipped("is outside of the folder");
    }
    let name = name.trim_end_matches('/');
    let name = match cfg!(windows) {
        true => name.replace('\\', "/"),
        // Here it can be part of a name.
        false => name.to_owned(),
    };
    let full = root.join(path);
    let Ok(data) = fs::symlink_metadata(&full) else {
        return match tag == LEFT_OUT && is_rust(&name) {
            true => Entry::Skipped("was left out by a sparse checkout"),
            // Git still lists files that were deleted.
            false => Entry::Nothing,
        };
    };
    if data.is_symlink() && (is_rust(&name) || full.is_dir()) {
        return Entry::Skipped(LINK);
    }
    if !data.is_dir() {
        return Entry::File(name);
    }
    // An empty folder is a repo that was not downloaded.
    let is_empty = fs::read_dir(&full).is_ok_and(|mut files| files.next().is_none());
    match full.join(".git").exists() || is_empty {
        true => Entry::Skipped(NESTED_REPO),
        false => Entry::Nothing,
    }
}

fn ask_git(root: &Path, problems: &mut Vec<Problem>) -> Result<Entries> {
    let args = [
        "ls-files",
        "-z",
        "-t",
        "--cached",
        "--others",
        "--exclude-standard",
    ];
    let output = git::run(root, &args).context("cannot list the files")?;
    if let Some(line) = output.errors.lines().next() {
        problems.push(Problem {
            path: ".".to_owned(),
            what: format!("git had trouble: {line}"),
        });
    }
    // Each entry is a letter, a space and a path.
    let entries = output.text.split(|&byte| byte == 0);
    Ok(entries
        .filter(|entry| entry.len() > 2)
        .map(|entry| (path_from(&entry[2..]), char::from(entry[0])))
        .collect())
}

/// Lists files without git. Skips hidden folders, and build output, which cargo
/// marks with a file called `CACHEDIR.TAG`.
fn walk(root: &Path, problems: &mut Vec<Problem>) -> Result<Entries> {
    let mut entries = Entries::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        let inside =
            fs::read_dir(&folder).with_context(|| format!("cannot open {}", folder.display()))?;
        for entry in inside {
            let entry = entry?;
            let path = entry.path();
            let name = path.strip_prefix(root)?.to_owned();
            if !entry.file_type()?.is_dir() || path.join(".git").exists() {
                entries.insert(name, '?');
            } else if path.join("CACHEDIR.TAG").exists() {
                problems.push(Problem {
                    path: name_of(&name),
                    what: "is marked as build output, so it was skipped".to_owned(),
                });
            } else if !entry.file_name().as_encoded_bytes().starts_with(b".") {
                folders.push(path);
            }
        }
    }
    Ok(entries)
}

/// Reads a file that somebody named in the command, wherever it is. Also gives the time
/// of its last change.
pub fn read_any(path: &Path) -> std::io::Result<(Vec<u8>, SystemTime)> {
    /// The index of a project with 300,000 lines has 50 MB.
    const MAX_SIZE: u64 = 1024 * 1024 * 1024;

    let data = fs::metadata(path)?;
    if !data.is_file() {
        return Err(std::io::Error::other("this is not a file"));
    }
    let mut bytes = Vec::new();
    let mut start = fs::File::open(path)?.take(MAX_SIZE + 1);
    start.read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SIZE {
        return Err(std::io::Error::other("it has more than 1 GB"));
    }
    Ok((bytes, data.modified()?))
}

/// The first of these files that changed after `time`, or that is gone.
pub fn changed_since<'a>(
    root: &Path,
    mut files: impl Iterator<Item = &'a str>,
    time: SystemTime,
) -> Option<&'a str> {
    files.find(|path| {
        let changed = fs::metadata(root.join(path)).and_then(|data| data.modified());
        changed.map_or(true, |changed| changed > time)
    })
}

/// `NotADirectory` means that a folder on the way was replaced by a file.
fn is_missing(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().canonicalize().unwrap();
        (folder, path)
    }

    #[test]
    fn the_outermost_repo_counts() {
        let (_keep, root) = folder();
        let inside = root.join("a/b/c");
        fs::create_dir_all(&inside).unwrap();
        assert_eq!(repo_around(&inside), None);
        fs::write(root.join("a/b/.git"), "").unwrap();
        assert_eq!(repo_around(&inside), Some(&*root.join("a/b")));
        fs::create_dir(root.join("a/.git")).unwrap();
        assert_eq!(repo_around(&inside), Some(&*root.join("a")));
    }

    #[test]
    fn a_git_error_is_not_hidden() {
        let (_keep, root) = folder();
        fs::write(root.join(".git"), "not a repo").unwrap();
        fs::write(root.join("a.rs"), "").unwrap();
        assert!(find(&root).is_err());
    }

    #[test]
    fn paths_that_leave_the_folder_are_skipped() {
        let (_keep, root) = folder();
        for path in ["../a.rs", "/etc/a.rs", "a/../../b.rs"] {
            let entry = look_at(&root, Path::new(path), 'H');
            assert!(matches!(entry, Entry::Skipped(_)), "{path}");
        }
    }

    #[test]
    fn a_huge_file_is_a_problem() {
        let (_keep, root) = folder();
        let file = File::create(root.join("a.rs")).unwrap();
        file.set_len(MAX_FILE_SIZE + 1).unwrap();
        assert_eq!(read(&root, "a.rs"), Err("is larger than 5 MB".into()));
    }

    #[test]
    fn a_missing_file_is_not_a_problem() {
        let (_keep, root) = folder();
        fs::write(root.join("a"), "").unwrap();
        assert_eq!(read(&root, "b.rs"), Ok(None));
        assert_eq!(read(&root, "a/b.rs"), Ok(None));
    }
}
