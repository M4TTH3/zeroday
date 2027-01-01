//! Runs the program on a small repo, the way a user would.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

use crate::fake_jev::{FakeJev, KEY};

/// A small git repo to scan, in its own temporary folder.
pub struct SystemTest {
    folder: TempDir,
    rules: &'static str,
    libraries: &'static str,
    jev: FakeJev,
}

/// What one scan did. It borrows the test, because the results are deleted
/// with it.
pub struct Scan<'a> {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    test: &'a SystemTest,
}

/// A file, a line, a rule and a status. Notes and issues are compared like this.
type Spot = (String, usize, String, String);

impl SystemTest {
    /// An empty repo. Add files with `file`.
    pub fn new() -> Self {
        let test = SystemTest {
            folder: tempfile::tempdir().unwrap(),
            rules: "unwrap",
            libraries: "",
            jev: FakeJev::start(),
        };
        fs::create_dir(test.repo()).unwrap();
        fs::create_dir(test.home()).unwrap();
        test.git(&["init", "--quiet"]);
        test
    }

    /// A copy of a folder from `tests/fixtures`.
    pub fn fixture(name: &str) -> Self {
        let test = SystemTest::new();
        copy_folder(&tests().join("fixtures").join(name), &test.repo());
        test.git(&["add", "."]);
        test
    }

    /// A repo with one file from a folder in `tests/fixtures`.
    pub fn with_case(fixture: &str, name: &str) -> Self {
        let path = tests().join("fixtures").join(fixture);
        let code = fs::read_to_string(path.join(name).with_extension("rs")).unwrap();
        SystemTest::new().file("src/lib.rs", &code)
    }

    /// Which rules to run, by ID, with commas in between. The default is
    /// `unwrap`.
    pub fn rules(mut self, rules: &'static str) -> Self {
        self.rules = rules;
        self
    }

    /// Which library files to use, by name, with commas in between. The default is none.
    pub fn libraries(mut self, libraries: &'static str) -> Self {
        self.libraries = libraries;
        self
    }

    /// What the fake Jev says to a question.
    pub fn jev_answers(self, question: &'static str, answer: f64) -> Self {
        self.jev_answers_code(question, "", answer)
    }

    /// The same, but only if this text is part of the code it sees.
    pub fn jev_answers_code(self, question: &'static str, code: &'static str, answer: f64) -> Self {
        self.jev.answer(question, code, answer);
        self
    }

    pub fn jev_is_down(self) -> Self {
        self.jev_goes_down_after(0)
    }

    /// Answers this many more requests, and then none.
    pub fn jev_goes_down_after(self, requests: usize) -> Self {
        self.jev.go_down_after(requests);
        self
    }

    /// Everything the fake Jev was asked.
    pub fn jev_requests(&self) -> Vec<Value> {
        self.jev.requests()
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

    /// Where answers are saved.
    pub fn cache(&self) -> PathBuf {
        self.home().join("zeroday")
    }

    /// A folder next to the repo, which a scan must never touch.
    pub fn outside(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn home(&self) -> PathBuf {
        self.folder.path().join("home")
    }

    pub fn git(&self, args: &[&str]) {
        self.git_in(&self.repo(), args);
    }

    pub fn git_in(&self, folder: &Path, args: &[&str]) {
        let result = self.run_git(folder, args);
        let errors = String::from_utf8_lossy(&result.stderr);
        assert!(result.status.success(), "git {args:?} failed: {errors}");
    }

    pub fn git_fails(&self, args: &[&str]) {
        assert!(!self.run_git(&self.repo(), args).status.success());
    }

    fn run_git(&self, folder: &Path, args: &[&str]) -> Output {
        let mut git = Command::new("git");
        git.arg("-C").arg(folder).args(args);
        self.clean(&mut git).output().unwrap()
    }

    /// Hides the settings of whoever runs the tests. Without this, running them
    /// from a git hook could change the wrong repo.
    fn clean<'c>(&self, command: &'c mut Command) -> &'c mut Command {
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("GIT_") {
                command.env_remove(name);
            }
        }
        command
            .env("HOME", self.home())
            .env("XDG_CONFIG_HOME", self.home())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            // The temporary folder can be in a git repo too.
            .env("GIT_CEILING_DIRECTORIES", self.folder.path())
    }

    pub fn scan(&self) -> Scan<'_> {
        self.scan_with(&[])
    }

    pub fn scan_with(&self, args: &[&str]) -> Scan<'_> {
        self.scan_folder(&self.repo(), args)
    }

    pub fn scan_folder(&self, folder: &Path, args: &[&str]) -> Scan<'_> {
        let mut command = self.command();
        command.arg(folder).arg("--out").arg(self.out()).args(args);
        self.run(&mut command)
    }

    /// `zeroday scan`, for tests that need unusual arguments.
    pub fn command(&self) -> Command {
        self.zeroday("scan")
    }

    /// Like `scan`, but the system stops the program after it worked for so many seconds, in all
    /// of its threads together. It does not count how long it waits if the computer is busy.
    pub fn scan_with_limit(&self, seconds: u32) -> Scan<'_> {
        let mut shell = Command::new("sh");
        shell
            .arg("-c")
            .arg(format!("ulimit -t {seconds} && exec \"$0\" \"$@\""))
            .arg(env!("CARGO_BIN_EXE_system-tests"));
        let command = self.set_up(&mut shell, "scan");
        command.arg(self.repo()).arg("--out").arg(self.out());
        self.run(command)
    }

    /// Any command, such as `check-rule`.
    pub fn zeroday(&self, name: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_system-tests"));
        self.set_up(&mut command, name);
        command
    }

    fn set_up<'c>(&self, command: &'c mut Command, name: &str) -> &'c mut Command {
        self.clean(command)
            .env("RULES", self.rules)
            .env("LIBRARIES", self.libraries)
            .env("XDG_CACHE_HOME", self.home())
            .env("ZERODAY_API_KEY", KEY)
            .env("ZERODAY_API_URL", self.jev.url())
            .arg(name)
    }

    /// Saves everything in the repo as a commit, with a tag of this name.
    pub fn commit(&self, name: &str) {
        self.git(&["config", "user.name", "test"]);
        self.git(&["config", "user.email", "test@localhost"]);
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--message", name]);
        self.git(&["tag", name]);
    }

    pub fn run(&self, command: &mut Command) -> Scan<'_> {
        let result = command.output().unwrap();
        Scan {
            exit_code: result.status.code().expect("the program was killed"),
            stdout: String::from_utf8(result.stdout).unwrap(),
            stderr: String::from_utf8(result.stderr).unwrap(),
            test: self,
        }
    }
}

impl Scan<'_> {
    /// Every issue, in the order of the manifest. Also checks that the manifest
    /// and the issue files agree.
    pub fn issues(&self) -> Vec<Value> {
        assert_ne!(self.exit_code, 2, "{}", self.stderr);
        let manifest = self.manifest();
        let ids = manifest["issues"].as_array().unwrap().iter();
        let ids: Vec<&str> = ids.map(|id| id.as_str().unwrap()).collect();

        let mut listed: Vec<_> = ids.iter().map(|id| format!("{id}.json")).collect();
        listed.sort();
        assert_eq!(listed, self.issue_files(), "the manifest is wrong");

        let folder = self.test.out().join("issues");
        let read = |id: &&str| read_json(&folder.join(format!("{id}.json")));
        ids.iter().map(read).collect()
    }

    /// The ID of every issue, in the order of the manifest.
    pub fn ids(&self) -> Vec<String> {
        let issues = self.issues();
        let id = |issue: &Value| issue["id"].as_str().unwrap().to_owned();
        issues.iter().map(id).collect()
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

    /// Each problem as `path what`.
    pub fn problems(&self) -> Vec<String> {
        let manifest = self.manifest();
        let problems = manifest["problems"].as_array().unwrap().iter();
        let text = |p: &Value, key: &str| p[key].as_str().unwrap().to_owned();
        problems
            .map(|p| format!("{} {}", text(p, "path"), text(p, "what")))
            .collect()
    }

    /// Checks that the scan worked and has nothing to report.
    pub fn assert_quiet(&self) {
        assert_eq!(self.issues(), Vec::<Value>::new());
        assert_eq!(self.problems(), Vec::<String>::new());
        assert_eq!(self.exit_code, 0, "{}", self.stderr);
    }

    /// Checks that issues and `expect:` notes match exactly, both ways. If there
    /// are `route:` notes for a rule, they have to match the routes too.
    pub fn assert_expected(&self) {
        let issues = self.issues();
        self.assert_routes(&issues);
        let mut found: Vec<Spot> = issues.iter().map(spot).collect();
        let mut missed = notes(&self.test.repo(), "expect");
        assert!(!missed.is_empty(), "no expect notes in this repo");
        // Take away one note for each issue, so doubles count too.
        found.retain(|issue| match missed.iter().position(|note| note == issue) {
            Some(index) => {
                missed.remove(index);
                false
            }
            None => true,
        });
        assert!(
            found.is_empty() && missed.is_empty(),
            "missed: {missed:#?}\nnot expected: {found:#?}"
        );
        assert_eq!(self.problems(), Vec::<String>::new());
    }

    /// The last step of a route has no note, because it is the issue itself.
    fn assert_routes(&self, issues: &[Value]) {
        let place = |(path, line, rule, _): Spot| (path, line, rule);
        let notes = notes(&self.test.repo(), "route").into_iter();
        let expected: BTreeSet<_> = notes.map(place).collect();
        let rules: BTreeSet<_> = expected.iter().map(|(.., rule)| rule.clone()).collect();
        let mut found = BTreeSet::new();
        for issue in issues {
            let (path, line, rule, _) = spot(issue);
            if !rules.contains(&rule) {
                continue;
            }
            let steps = issue["route"].as_array().unwrap().iter();
            let steps = steps.map(|step| {
                let path = step["path"].as_str().unwrap().to_owned();
                (path, step["line"].as_u64().unwrap() as usize, rule.clone())
            });
            let mut steps: Vec<_> = steps.collect();
            assert_eq!(steps.pop(), Some((path, line, rule)), "it ends elsewhere");
            found.extend(steps);
        }
        assert_eq!(found, expected, "the route is wrong");
    }

    /// Compares the whole output folder with a saved copy, but not how long it took.
    /// Run the tests with `UPDATE_SNAPSHOTS=1` to save a new one.
    pub fn assert_snapshot(&self, name: &str) {
        let saved = tests().join("snapshots").join(name);
        if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
            if saved.exists() {
                fs::remove_dir_all(&saved).unwrap();
            }
            copy_folder(&self.test.out(), &saved);
            let manifest = saved.join("manifest.json");
            let text = fs::read_to_string(&manifest).unwrap();
            fs::write(&manifest, without_times(&text)).unwrap();
        }
        let (new, old) = (read_folder(&self.test.out()), read_folder(&saved));
        for (path, text) in &new {
            let text = &without_times(text);
            let old = old.get(path).map_or("", String::as_str);
            assert_eq!(text, old, "{} changed", path.display());
        }
        assert_eq!(new.len(), old.len(), "a file is gone");
    }
}

/// Every `"seconds"` is 0 after this.
fn without_times(text: &str) -> String {
    const KEY: &str = "\"seconds\": ";
    let lines = text.split_inclusive('\n').map(|line| {
        let Some((before, time)) = line.split_once(KEY) else {
            return line.to_owned();
        };
        let after = time.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        format!("{before}{KEY}0.0{after}")
    });
    lines.collect()
}

fn spot(issue: &Value) -> Spot {
    let text = |key: &str| issue[key].as_str().unwrap().to_owned();
    let line = issue["line"].as_u64().unwrap() as usize;
    (text("path"), line, text("rule"), text("status"))
}

/// Reads notes such as `// expect: unwrap` or `-- expect: unwrap dismissed`.
/// Several notes on one line are separated by commas.
fn notes(repo: &Path, kind: &str) -> Vec<Spot> {
    let mut notes = Vec::new();
    let is_text = |path: &PathBuf| path.extension().is_none_or(|end| end != "scip");
    for path in files_in(repo).into_iter().filter(is_text) {
        let text = fs::read_to_string(repo.join(&path)).unwrap();
        for (index, line) in text.lines().enumerate() {
            let Some((_, list)) = line.split_once(&format!(" {kind}: ")) else {
                continue;
            };
            for note in list.split(',') {
                let mut words = note.split_whitespace();
                let rule = words.next().expect("a note needs a rule").to_owned();
                let status = words.next().unwrap_or("open").to_owned();
                let path = path.to_str().unwrap().to_owned();
                notes.push((path, index + 1, rule, status));
            }
        }
    }
    notes
}

fn read_json(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

/// The text of every file in a folder.
pub fn read_folder(folder: &Path) -> BTreeMap<PathBuf, String> {
    let names = files_in(folder).into_iter();
    let files = names.map(|name| {
        let text = fs::read_to_string(folder.join(&name)).unwrap();
        (name, text)
    });
    files.collect()
}

/// Every file in a folder, except what git and cargo keep for themselves. An
/// editor also runs cargo.
fn files_in(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut todo = vec![folder.to_owned()];
    while let Some(next) = todo.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() && !path.ends_with(".git") && !path.ends_with("target") {
                todo.push(path);
            } else if path.is_file() && !path.ends_with("Cargo.lock") {
                files.push(path.strip_prefix(folder).unwrap().to_owned());
            }
        }
    }
    files
}

pub fn copy_folder(from: &Path, to: &Path) {
    for name in files_in(from) {
        let target = to.join(&name);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(from.join(name), target).unwrap();
    }
}

fn tests() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}
