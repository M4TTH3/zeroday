//! Runs git in a repo we do not trust.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::problem::{Problem, printable};
use crate::source::{
    LINK, MAX_FILE_SIZE, NESTED_REPO, ODD_NAME, Source, TOO_BIG, copied_libraries, is_in, left_out,
    name_of, path_from,
};

/// Git normally needs less than a second. Some `.gitignore` files take forever.
const TIME_LIMIT: Duration = Duration::from_secs(60);

/// What a git command printed.
pub struct Output {
    pub text: Vec<u8>,
    /// What went wrong, even if git went on.
    pub errors: String,
}

/// Runs a git command in a folder. Fails if git does.
pub fn run(folder: &Path, args: &[&str]) -> Result<Output> {
    let mut command = command(folder);
    command.args(args);
    finish(command, TIME_LIMIT)
}

/// Where a folder is in its git repo, such as `backend/`. Empty at the top, and if
/// there is no repo.
pub fn prefix_of(folder: &Path) -> String {
    let output = run(folder, &["rev-parse", "--show-prefix"]);
    let text = output.map(|output| output.text).unwrap_or_default();
    let text = String::from_utf8(text).unwrap_or_default();
    text.strip_suffix('\n').unwrap_or(&text).to_owned()
}

/// Runs a program, and stops it if it takes too long.
fn finish(mut command: Command, limit: Duration) -> Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot run git")?;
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
        bail!("git took more than a minute");
    };
    let worked = child.wait()?.success();
    let errors = errors.recv()??;
    let errors = printable(String::from_utf8_lossy(&errors).trim());
    if !worked {
        bail!("git failed: {errors}");
    }
    Ok(Output {
        text: text?,
        errors,
    })
}

fn command(folder: &Path) -> Command {
    let mut command = Command::new("git");
    // Such as `GIT_DIR`, which leads to another repo when we run in a git hook.
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text.starts_with("GIT_") && !text.starts_with("GIT_CONFIG") {
            command.env_remove(name);
        }
    }
    command
        // Settings in the scanned repo could make git run a program, or hide
        // files from us.
        .args(["-c", "core.fsmonitor=false"])
        .args(["-c", "safe.bareRepository=explicit"])
        .args(["-c", "core.ignoreCase=false"])
        // We look for some of its messages.
        .env("LC_ALL", "C")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        // The repo could say to read one commit when we ask for another.
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .arg("-C")
        .arg(folder);
    command
}

/// The files of one commit. Nothing in the folder is changed to read them.
pub struct Commit {
    /// Its full hash.
    pub hash: String,
    paths: Vec<String>,
    /// Git's name for the content of each file, and its size.
    contents: Vec<(String, u64)>,
    /// What is in the commit but cannot be read.
    skipped: Vec<Problem>,
    reader: Mutex<Reader>,
}

impl Commit {
    /// Opens a commit by its hash, tag or branch.
    pub fn open(folder: &Path, name: &str) -> Result<Self> {
        if name.starts_with('-') {
            bail!("{name} is not a commit");
        }
        let hash = run(
            folder,
            &["rev-parse", "--verify", &format!("{name}^{{commit}}")],
        )
        .with_context(|| format!("there is no commit {name}"))?;
        // Git would take the tag, and anybody can make one with the name of a branch.
        if hash.errors.contains("ambiguous") {
            bail!("{name} is a tag and a branch. Write refs/heads/{name} for the branch");
        }
        let hash = String::from_utf8(hash.text)?.trim().to_owned();
        let list = run(folder, &["ls-tree", "-r", "-z", "-l", &hash])?;
        let lines = list.text.split(|&byte| byte == 0);
        let mut files = Vec::new();
        let mut skipped = Vec::new();
        for line in lines.filter(|line| !line.is_empty()) {
            match entry(line) {
                Ok(file) => files.push(file),
                Err(problem) => skipped.push(problem),
            }
        }
        files.sort();
        let copied = copied_libraries(files.iter().map(|(path, _)| path.as_str()));
        files.retain(|(path, _)| !is_in(path, &copied));
        skipped.extend(left_out(copied));
        let (paths, contents) = files.into_iter().unzip();
        Ok(Commit {
            hash,
            paths,
            contents,
            skipped,
            reader: Mutex::new(Reader::start(folder)?),
        })
    }
}

/// Reads a line such as `100644 blob 8c1e0f 120\tsrc/lib.rs`. The error says why
/// something cannot be read.
fn entry(line: &[u8]) -> Result<(String, (String, u64)), Problem> {
    let mut parts = line.splitn(2, |&byte| byte == b'\t');
    let about = String::from_utf8_lossy(parts.next().unwrap_or_default());
    let path = path_from(parts.next().unwrap_or_default());
    let skipped = |what: &str| Problem {
        path: name_of(&path),
        what: what.to_owned(),
    };
    let about: Vec<&str> = about.split_whitespace().collect();
    let [mode, kind, hash, size] = about[..] else {
        return Err(skipped("could not be read"));
    };
    match (kind, path.to_str(), size.parse()) {
        ("commit", ..) => Err(skipped(NESTED_REPO)),
        _ if mode.starts_with("12") => Err(skipped(LINK)),
        (_, None, _) => Err(skipped(ODD_NAME)),
        (_, Some(path), Ok(size)) => Ok((path.to_owned(), (hash.to_owned(), size))),
        (_, _, Err(_)) => Err(skipped("could not be read, because git does not have it")),
    }
}

impl Source for Commit {
    fn paths(&self) -> &[String] {
        &self.paths
    }

    fn skipped(&self) -> &[Problem] {
        &self.skipped
    }

    fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let Ok(index) = self.paths.binary_search_by(|p| p.as_str().cmp(path)) else {
            return Ok(None);
        };
        let (hash, size) = &self.contents[index];
        if *size > MAX_FILE_SIZE {
            return Err(TOO_BIG.into());
        }
        let mut reader = self.reader.lock().map_err(|_| "git stopped")?;
        reader
            .read(hash)
            .map(Some)
            .map_err(|error| format!("could not be read: {error:#}"))
    }
}

/// A git program that gives the content of one file after another.
struct Reader {
    child: Child,
    ask: ChildStdin,
    answer: BufReader<ChildStdout>,
}

impl Reader {
    fn start(folder: &Path) -> Result<Self> {
        let mut child = command(folder)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("cannot run git")?;
        Ok(Reader {
            ask: child.stdin.take().context("no input")?,
            answer: BufReader::new(child.stdout.take().context("no output")?),
            child,
        })
    }

    fn read(&mut self, hash: &str) -> Result<Vec<u8>> {
        writeln!(self.ask, "{hash}")?;
        // The answer is `8c1e0f blob 120`, then the content and a new line.
        let mut about = String::new();
        self.answer.read_line(&mut about)?;
        let size = about
            .trim()
            .rsplit(' ')
            .next()
            .and_then(|size| size.parse().ok());
        let size: usize = size.context("git does not have it")?;
        let mut bytes = vec![0; size + 1];
        self.answer.read_exact(&mut bytes)?;
        bytes.pop();
        Ok(bytes)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_that_hangs_is_stopped() {
        let mut command = Command::new("sleep");
        command.arg("30");
        let start = std::time::Instant::now();
        assert!(finish(command, Duration::from_millis(50)).is_err());
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn everything_in_a_commit_is_listed() {
        let line = |about: &str| format!("{about}\tsrc/my file.rs").into_bytes();
        let expected = ("src/my file.rs".to_owned(), ("8c1e0f".to_owned(), 12));
        for mode in ["100644", "100755"] {
            assert_eq!(
                entry(&line(&format!("{mode} blob 8c1e0f     12"))),
                Ok(expected.clone())
            );
        }
        for (about, what) in [
            ("120000 blob 8c1e0f 12", LINK),
            ("160000 commit 8c1e0f -", NESTED_REPO),
            (
                "100644 blob 8c1e0f -",
                "could not be read, because git does not have it",
            ),
            ("", "could not be read"),
        ] {
            let problem = entry(&line(about)).unwrap_err();
            assert_eq!((&*problem.path, &*problem.what), ("src/my file.rs", what));
        }
        assert!(entry(b"100644 blob 8c1e0f 12\ta\xff.rs").is_err());
    }
}
