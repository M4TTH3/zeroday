//! Runs the real program on a small repo, the way a user would.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

/// A small git repo to scan, in its own temporary folder.
pub struct SystemTest {
    folder: TempDir,
}

/// What one scan did. It borrows the test, because the results are deleted with it.
pub struct Scan<'a> {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    test: &'a SystemTest,
}

/// A rule, a file, a line and a status. Notes and findings are compared in this form.
type Spot = (String, usize, String, String);

impl SystemTest {
    /// An empty repo. Add files with `file`.
    pub fn new() -> Self {
        let test = SystemTest {
            folder: tempfile::tempdir().unwrap(),
        };
        fs::create_dir(test.repo()).unwrap();
        test.git(&["init", "--quiet"]);
        test
    }

    /// A copy of a folder from `tests/fixtures`.
    pub fn fixture(name: &str) -> Self {
        let test = SystemTest::new();
        copy_folder(
            &manifest_dir().join("tests/fixtures").join(name),
            &test.repo(),
        );
        test.git(&["add", "."]);
        test
    }

    pub fn file(self, path: &str, text: &str) -> Self {
        self.write(path, text);
        self
    }

    pub fn write(&self, path: &str, text: &str) {
        let path = self.repo().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn repo(&self) -> PathBuf {
        self.folder.path().join("repo")
    }

    pub fn out(&self) -> PathBuf {
        self.folder.path().join("out")
    }

    pub fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(self.repo())
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    }

    pub fn scan(&self) -> Scan<'_> {
        self.scan_with(&[])
    }

    pub fn scan_with(&self, args: &[&str]) -> Scan<'_> {
        let result = Command::new(env!("CARGO_BIN_EXE_zeroday"))
            .arg("scan")
            .arg(self.repo())
            .arg("--out")
            .arg(self.out())
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();
        Scan {
            exit_code: result.status.code().expect("the program was killed"),
            stdout: String::from_utf8(result.stdout).unwrap(),
            stderr: String::from_utf8(result.stderr).unwrap(),
            test: self,
        }
    }
}

impl Scan<'_> {
    /// Every issue file, by ID.
    pub fn issues(&self) -> BTreeMap<String, Value> {
        let mut issues = BTreeMap::new();
        for entry in fs::read_dir(self.test.out().join("issues")).unwrap() {
            let path = entry.unwrap().path();
            let id = path.file_stem().unwrap().to_str().unwrap().to_owned();
            issues.insert(id, read_json(&path));
        }
        issues
    }

    /// The name of every file in the `issues` folder.
    pub fn issue_files(&self) -> Vec<String> {
        let folder = fs::read_dir(self.test.out().join("issues")).unwrap();
        let mut names: Vec<_> = folder
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    pub fn manifest(&self) -> Value {
        read_json(&self.test.out().join("manifest.json"))
    }

    /// Checks that findings and `// expect:` notes match exactly, both ways.
    pub fn assert_expected(&self) {
        assert_eq!(self.exit_code, 0, "{}", self.stderr);
        let mut found: Vec<Spot> = self
            .issues()
            .values()
            .map(|issue| {
                (
                    issue["path"].as_str().unwrap().to_owned(),
                    issue["line"].as_u64().unwrap() as usize,
                    issue["rule"].as_str().unwrap().to_owned(),
                    issue["status"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        let mut expected = Vec::new();
        let repo = self.test.repo();
        collect_notes(&repo, &repo, &mut expected);
        found.sort();
        expected.sort();

        assert!(!expected.is_empty(), "no expect notes in this repo");
        let missed: Vec<_> = expected.iter().filter(|e| !found.contains(e)).collect();
        let extra: Vec<_> = found.iter().filter(|f| !expected.contains(f)).collect();
        assert!(
            found == expected,
            "missed: {missed:#?}\nnot expected: {extra:#?}"
        );
    }

    /// Compares the whole output folder with a saved copy.
    /// Run the tests with `UPDATE_SNAPSHOTS=1` to save a new one.
    pub fn assert_snapshot(&self, name: &str) {
        let saved = manifest_dir().join("tests/snapshots").join(name);
        if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
            if saved.exists() {
                fs::remove_dir_all(&saved).unwrap();
            }
            copy_folder(&self.test.out(), &saved);
        }
        assert_eq!(read_folder(&self.test.out()), read_folder(&saved));
    }
}

/// Reads notes such as `// expect: unwrap` or `// expect: unwrap dismissed`.
/// Several notes on one line are separated by commas.
fn collect_notes(repo: &Path, folder: &Path, notes: &mut Vec<Spot>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_notes(repo, &path, notes);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let name = path.strip_prefix(repo).unwrap().to_str().unwrap();
            for (index, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
                let Some((_, note)) = line.split_once("// expect:") else {
                    continue;
                };
                for part in note.split(',') {
                    let mut words = part.split_whitespace();
                    let rule = words.next().expect("a note needs a rule").to_owned();
                    let status = words.next().unwrap_or("open").to_owned();
                    notes.push((name.to_owned(), index + 1, rule, status));
                }
            }
        }
    }
}

fn read_json(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

fn read_folder(folder: &Path) -> BTreeMap<PathBuf, String> {
    let mut files = BTreeMap::new();
    let mut todo = vec![folder.to_owned()];
    while let Some(next) = todo.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else {
                let name = path.strip_prefix(folder).unwrap().to_owned();
                files.insert(name, fs::read_to_string(&path).unwrap());
            }
        }
    }
    files
}

fn copy_folder(from: &Path, to: &Path) {
    for (name, text) in read_folder(from) {
        let target = to.join(name);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, text).unwrap();
    }
}

fn manifest_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}
