//! Runs git in a repo we do not trust.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::files::{MAX_FILE_SIZE, TOO_BIG, printable};
use crate::scan::Source;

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
    command
        // Settings in the scanned repo could make git run a program, or hide
        // files from us.
        .args(["-c", "core.fsmonitor=false"])
        .args(["-c", "safe.bareRepository=explicit"])
        .args(["-c", "core.ignoreCase=false"])
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .arg("-C")
        .arg(folder);
    // Set when we run from a git hook, where they may point to another repo.
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        command.env_remove(name);
    }
    command
}

/// The files of one commit. Nothing in the folder is changed to read them.
pub struct Commit {
    paths: Vec<String>,
    /// Git's name for the content of each file, and its size.
    contents: Vec<(String, u64)>,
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
        let hash = String::from_utf8(hash.text)?;
        let list = run(folder, &["ls-tree", "-r", "-z", "-l", hash.trim()])?;
        let mut files: Vec<_> = list
            .text
            .split(|&byte| byte == 0)
            .filter_map(entry)
            .collect();
        files.sort();
        let (paths, contents) = files.into_iter().unzip();
        Ok(Commit {
            paths,
            contents,
            reader: Mutex::new(Reader::start(folder)?),
        })
    }
}

/// Reads a line such as `100644 blob 8c1e0f 120\tsrc/lib.rs`. Links and other
/// repos are left out.
fn entry(line: &[u8]) -> Option<(String, (String, u64))> {
    let (about, path) = std::str::from_utf8(line).ok()?.split_once('\t')?;
    let mut about = about.split_whitespace();
    let is_file = about.next()?.starts_with("100") && about.next()? == "blob";
    let content = (about.next()?.to_owned(), about.next()?.parse().ok()?);
    is_file.then(|| (path.to_owned(), content))
}

impl Source for Commit {
    fn paths(&self) -> &[String] {
        &self.paths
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
    fn only_normal_files_are_listed() {
        let line = |mode: &str| format!("{mode} 8c1e0f     12\tsrc/my file.rs");
        let expected = ("src/my file.rs".to_owned(), ("8c1e0f".to_owned(), 12));
        assert_eq!(
            entry(line("100644 blob").as_bytes()),
            Some(expected.clone())
        );
        assert_eq!(entry(line("100755 blob").as_bytes()), Some(expected));
        assert_eq!(entry(line("120000 blob").as_bytes()), None);
        assert_eq!(entry(b"160000 commit 8c1e0f       -\tvendor"), None);
        assert_eq!(entry(b""), None);
    }
}
