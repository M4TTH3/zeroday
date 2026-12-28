//! Finds and reads the files of a project.
//!
//! The project may come from a stranger, so nothing in it is trusted. Nothing
//! outside the folder is read, and anything skipped is listed as a problem.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::scan::Problem;

/// Bigger files are skipped. Real code stays far below this.
const MAX_FILE_SIZE: u64 = 5 * 1024 * 1024;

/// Git normally needs less than a second. Some `.gitignore` files take forever.
const GIT_TIME_LIMIT: Duration = Duration::from_secs(60);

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
    Ok(found)
}

/// Whether a path is a Rust file.
pub fn is_rust(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("rs"))
}

/// Reads a file. Gives `None` if it was deleted.
pub fn read(root: &Path, path: &str) -> Result<Option<Vec<u8>>, String> {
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
        return Err("is larger than 5 MB".into());
    }
    Ok(Some(bytes))
}

/// The path as text. Bytes that are not text are written like `\xFF`.
fn name_of(path: &Path) -> String {
    match path.to_str() {
        Some(name) => name.trim_end_matches('/').to_owned(),
        None => format!("{path:?}").trim_matches('"').to_owned(),
    }
}

/// Replaces letters that could confuse a terminal or another program.
pub fn printable(text: &str) -> String {
    let mut result = String::new();
    for letter in text.chars() {
        match letter.is_control() && letter != '\n' {
            true => result.extend(letter.escape_default()),
            false => result.push(letter),
        }
    }
    result
}

const LINK: &str = "is a link, and links are not followed";
const NESTED_REPO: &str = "is a separate git repo, so scan it on its own";

enum Entry {
    File(String),
    Skipped(&'static str),
    Nothing,
}

fn look_at(root: &Path, path: &Path, tag: char) -> Entry {
    let Some(name) = path.to_str() else {
        return Entry::Skipped("has a name that is not valid text");
    };
    // A damaged git index can name files outside of the repo.
    let is_normal = |part| matches!(part, Component::Normal(_));
    if !path.components().all(is_normal) {
        return Entry::Skipped("is outside of the folder");
    }
    let name = name.trim_end_matches('/').replace('\\', "/");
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
    let mut command = Command::new("git");
    command
        // Settings in the scanned repo could make git run a program, or hide
        // files from us.
        .args(["-c", "core.fsmonitor=false"])
        .args(["-c", "safe.bareRepository=explicit"])
        .args(["-c", "core.ignoreCase=false"])
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "-t"])
        .args(["--cached", "--others", "--exclude-standard"]);
    // Set when we run from a git hook, where they may point to another repo.
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        command.env_remove(name);
    }
    let output = run(command, GIT_TIME_LIMIT)?;
    let said = printable(String::from_utf8_lossy(&output.errors).trim());
    if !output.worked {
        bail!("git could not list the files: {said}");
    }
    if let Some(line) = said.lines().next() {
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

struct Output {
    worked: bool,
    text: Vec<u8>,
    errors: Vec<u8>,
}

/// Runs a program, and stops it if it takes too long.
fn run(mut command: Command, limit: Duration) -> Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot run git, which lists the files to scan")?;
    let read_all = |mut from: Box<dyn Read + Send>| {
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let result = from.read_to_end(&mut bytes).map(|_| bytes);
            // Nobody listens any more if the time was up.
            let _ = send.send(result);
        });
        receive
    };
    let text = read_all(Box::new(child.stdout.take().context("no output")?));
    let errors = read_all(Box::new(child.stderr.take().context("no output")?));
    let Ok(text) = text.recv_timeout(limit) else {
        child.kill()?;
        child.wait()?;
        bail!("git took more than a minute to list the files");
    };
    Ok(Output {
        worked: child.wait()?.success(),
        text: text?,
        errors: errors.recv()??,
    })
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
    fn a_git_error_is_not_hidden() {
        let (_keep, root) = folder();
        fs::write(root.join(".git"), "not a repo").unwrap();
        fs::write(root.join("a.rs"), "").unwrap();
        assert!(find(&root).is_err());
    }

    #[test]
    fn a_program_that_hangs_is_stopped() {
        let mut command = Command::new("sleep");
        command.arg("30");
        let start = std::time::Instant::now();
        assert!(run(command, Duration::from_millis(50)).is_err());
        assert!(start.elapsed() < Duration::from_secs(10));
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

    #[test]
    #[cfg(unix)]
    fn odd_names_stay_different() {
        assert_eq!(name_of(&path_from(b"a\xff.rs")), "a\\xFF.rs");
        assert_eq!(name_of(Path::new("vendor/")), "vendor");
    }

    #[test]
    fn control_letters_are_made_visible() {
        assert_eq!(printable("a\u{1b}[2Jé"), "a\\u{1b}[2Jé");
    }
}
