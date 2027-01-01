//! Reads and connects the files of a project.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rayon::prelude::*;
use zeroday_ast::{Package, Project, Tree, Why};
use zeroday_scip::Index;
use zeroday_sdk::Texts;

use crate::crash::catch;
use crate::index::{Used, look_up};
use crate::libraries::LibraryFiles;
use crate::packages;
use crate::problem::Problem;
use crate::source::{Source, is_rust};

/// A project that is ready for the rules.
pub struct Loaded {
    pub project: Project,
    /// Such as files that could not be read.
    pub problems: Vec<Problem>,
    /// What the index was good for, if there is one.
    pub index: Option<Used>,
}

/// Reads every Rust file. `usual` is the package that files are in when there is
/// no `Cargo.toml`.
pub fn load(
    texts: &PlainTexts,
    usual: Option<Package>,
    indexes: &[Index],
    libraries: &LibraryFiles,
) -> Loaded {
    let paths = texts.source.paths().iter();
    let (rust, other): (Vec<&String>, Vec<&String>) = paths.partition(|path| is_rust(path));
    let mut found = packages::find(other.into_iter(), |path| texts.read(path));
    if found.packages.is_empty() {
        found.packages.extend(usual);
    }
    found.problems.extend_from_slice(texts.source.skipped());
    let mut trees = Vec::new();
    let (files, left_out) = read_rust(texts.source, rust);
    if left_out > 0 {
        found.problems.push(Problem::anywhere(format!(
            "there are more than 200 MB of Rust code, so {left_out} files were not read"
        )));
    }
    for (path, result) in files {
        match result {
            Ok(tree) => trees.push((path, tree)),
            Err(what) => found.problems.push(Problem { path, what }),
        }
    }
    let indexed = look_up(indexes, &trees);
    found.problems.extend(indexed.problems);
    Loaded {
        project: Project::with_known(trees, found.packages, indexed.methods, libraries.all()),
        problems: found.problems,
        index: (!indexes.is_empty()).then_some(indexed.used),
    }
}

/// A file, or why it could not be read.
type Parsed = (String, Result<Tree, String>);

/// Reads and parses files. Leaves out those that were deleted. Also gives the
/// number of files there was no room for.
fn read_rust(source: &dyn Source, paths: Vec<&String>) -> (Vec<Parsed>, usize) {
    /// Parsing takes about 90 times the size of a file in memory, so big files
    /// are parsed one after another.
    const BIG: usize = 512 * 1024;
    /// No repo we know has half of this, and it needs about 10 GB.
    const MAX_TOTAL: usize = 200 * 1024 * 1024;

    let read = |path: &String| {
        let text = source
            .read(path)
            .transpose()?
            .and_then(|bytes| String::from_utf8(bytes).map_err(|_| "is not valid text".to_owned()));
        Some((path.clone(), text))
    };
    let mut texts: Vec<(String, Result<String, String>)> = Vec::new();
    let mut total = 0;
    let mut left_out = 0;
    for paths in paths.chunks(64) {
        if total > MAX_TOTAL {
            left_out += paths.len();
            continue;
        }
        let first = texts.len();
        texts.par_extend(paths.par_iter().copied().filter_map(read));
        let lengths = texts[first..].iter().flat_map(|(_, text)| text);
        total += lengths.map(String::len).sum::<usize>();
    }
    let is_big = |text: &Result<String, String>| text.as_ref().is_ok_and(|text| text.len() > BIG);
    let (big, small): (Vec<_>, Vec<_>) = texts.into_iter().partition(|(_, text)| is_big(text));

    let clock = Clock::default();
    let parse = |(path, text): (String, Result<String, String>)| {
        let tree = text.and_then(|text| {
            let limit = clock.limit(text.len());
            let tree = catch(|| zeroday_rust::read_with_limit(text, limit));
            if let Ok(tree) = &tree {
                clock.add(tree, limit);
            }
            tree.map_err(|what| format!("could not be read, which is a bug in zeroday: {what}"))
        });
        (path, tree)
    };
    let (mut trees, more): (Vec<_>, Vec<_>) = rayon::join(
        || big.into_iter().map(parse).collect(),
        || small.into_par_iter().map(parse).collect(),
    );
    trees.extend(more);
    trees.sort_by(|a, b| a.0.cmp(&b.0));
    (trees, left_out)
}

/// Keeps many files that take too long from taking forever.
#[derive(Default)]
struct Clock {
    /// How long those took together, in seconds.
    wasted: AtomicU64,
}

impl Clock {
    /// How long the next file may take.
    fn limit(&self, length: usize) -> Duration {
        const MAX_WASTED: u64 = 60;

        let usual = zeroday_rust::usual_limit(length);
        match self.wasted.load(Ordering::Relaxed) < MAX_WASTED {
            true => usual,
            false => usual / 10,
        }
    }

    fn add(&self, tree: &Tree, limit: Duration) {
        if tree.unread().iter().any(|part| part.why == Why::TooSlow) {
            self.wasted.fetch_add(limit.as_secs(), Ordering::Relaxed);
        }
    }
}

/// Reads files when a rule asks for their text.
pub struct PlainTexts<'a> {
    source: &'a dyn Source,
    problems: Mutex<BTreeSet<Problem>>,
}

impl<'a> PlainTexts<'a> {
    pub fn new(source: &'a dyn Source) -> Self {
        PlainTexts {
            source,
            problems: Mutex::default(),
        }
    }

    /// The files that could not be read.
    pub fn problems(&self) -> BTreeSet<Problem> {
        self.problems
            .lock()
            .map(|all| all.clone())
            .unwrap_or_default()
    }
}

impl Texts for PlainTexts<'_> {
    fn paths(&self) -> &[String] {
        self.source.paths()
    }

    fn read(&self, path: &str) -> Option<String> {
        match self.source.read(path) {
            Ok(bytes) => Some(text_of(&bytes?)),
            Err(what) => {
                let path = path.to_owned();
                let mut problems = self.problems.lock().ok()?;
                problems.insert(Problem { path, what });
                None
            }
        }
    }
}

/// The text in a file. A few odd bytes are fine. Files from Windows can start
/// with a mark, which also says if they use two bytes for each letter.
fn text_of(bytes: &[u8]) -> String {
    let (letter, rest): (fn([u8; 2]) -> u16, _) = match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => return String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => (u16::from_le_bytes, rest),
        [0xFE, 0xFF, rest @ ..] => (u16::from_be_bytes, rest),
        _ => return String::from_utf8_lossy(bytes).into_owned(),
    };
    let letters = rest.as_chunks().0.iter().map(|&pair| letter(pair));
    char::decode_utf16(letters)
        .map(|letter| letter.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_windows_is_read() {
        assert_eq!(text_of(b"\xFF\xFEd\0r\0"), "dr");
        assert_eq!(text_of(b"\xFE\xFF\0d\0r"), "dr");
        assert_eq!(text_of(b"\xEF\xBB\xBFdr"), "dr");
        assert_eq!(text_of(b"dr\xFF"), "dr\u{FFFD}");
    }
}
