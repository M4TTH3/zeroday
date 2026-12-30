use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use globset::GlobBuilder;
use regex::Regex;
use zeroday_ast::{FileId, Place, Span};

use crate::code::shorten;
use crate::{Code, RuleRun, secrets};

/// Files as plain text.
#[doc(hidden)]
pub trait Texts: Sync {
    /// The paths of all files in the project.
    fn paths(&self) -> &[String];

    /// Reads a file. Gives `None` if it is gone or cannot be read.
    fn read(&self, path: &str) -> Option<String>;
}

/// A piece of text, such as a comment or a match in a settings file.
#[derive(Clone, Debug, PartialEq)]
pub struct TextHit<'a> {
    file: Arc<File<'a>>,
    line: usize,
    range: Range<usize>,
}

impl TextHit<'_> {
    /// The path of the file.
    pub fn file(&self) -> &str {
        self.file.path
    }

    /// The line the text starts on, counted from 1.
    pub fn line(&self) -> usize {
        self.line
    }

    /// The text that was found.
    pub fn text(&self) -> &str {
        &self.file.text[self.range.clone()]
    }

    pub(crate) fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// The text without secrets, cut off if it is long.
    pub(crate) fn shown(&self) -> String {
        shorten(&self.file.text, self.range(), &self.file.secrets)
    }

    /// The line around it, without the spaces that come and go with layout. A new
    /// match on another line does not change it, so it is good for an ID.
    pub(crate) fn signature(&self) -> String {
        line_around(&self.file.text, self.range.start, &self.file.secrets)
    }

    /// The code it is in. `None` if the file is not Rust.
    pub(crate) fn code(&self) -> Option<Code<'_>> {
        let file = self.file.code?;
        Some(file.at(file.source().tree.node_at(Span {
            start: self.range.start as u32,
            end: self.range.end as u32,
        })))
    }
}

/// Shared by all hits in one file. There can be millions, so they are small.
#[derive(Debug, PartialEq)]
struct File<'a> {
    path: &'a str,
    text: Cow<'a, str>,
    secrets: Cow<'a, [Range<usize>]>,
    /// The same file as a tree, if it is Rust.
    code: Option<Code<'a>>,
}

pub fn find<'a>(run: &'a RuleRun<'a>, files: &str, pattern: &str) -> Vec<TextHit<'a>> {
    let glob = GlobBuilder::new(files)
        // `a/*.sql` does not go into folders of `a`. `a/**/*.sql` does.
        .literal_separator(true)
        .build()
        .unwrap_or_else(|error| panic!("bad file pattern: {error}"))
        .compile_matcher();
    let pattern = Regex::new(pattern).unwrap_or_else(|error| panic!("bad text pattern: {error}"));

    let mut hits = Vec::new();
    for path in run
        .sources
        .texts()
        .paths()
        .iter()
        .filter(|p| glob.is_match(p))
    {
        let rust = run.sources.project().find(path);
        let text = match rust {
            Some(id) => Cow::Borrowed(run.sources.project().file(id).tree.source()),
            None => match run.sources.texts().read(path) {
                Some(text) => Cow::Owned(text),
                None => continue,
            },
        };
        if !pattern.is_match(&text) {
            continue;
        }
        let file = match rust {
            Some(id) => rust_file(run, id),
            None => File {
                path,
                secrets: Cow::Owned(secrets::find(&text)),
                text,
                code: None,
            },
        };
        let file = Arc::new(file);
        let places = pattern.find_iter(&file.text).map(|found| found.range());
        hits.extend(all(&file, places));
    }
    hits
}

pub fn comments<'a>(run: &'a RuleRun<'a>, id: FileId) -> Vec<TextHit<'a>> {
    hits(run, id, run.sources.project().file(id).tree.comments())
}

/// These places in a Rust file. They have to be in order.
pub fn hits<'a>(run: &'a RuleRun<'a>, id: FileId, places: &[Span]) -> Vec<TextHit<'a>> {
    if places.is_empty() {
        return Vec::new();
    }
    let file = Arc::new(rust_file(run, id));
    let places = places.iter();
    all(&file, places.map(|c| c.start as usize..c.end as usize)).collect()
}

fn rust_file<'a>(run: &'a RuleRun<'a>, id: FileId) -> File<'a> {
    let file = run.sources.project().file(id);
    let node = file.tree.root();
    File {
        path: &file.path,
        text: Cow::Borrowed(file.tree.source()),
        secrets: Cow::Borrowed(run.sources.secrets(id)),
        code: Some(Code::new(run, Place { file: id, node })),
    }
}

/// Turns places in a file into hits. They have to be in order.
fn all<'a>(
    file: &Arc<File<'a>>,
    places: impl Iterator<Item = Range<usize>>,
) -> impl Iterator<Item = TextHit<'a>> {
    let (mut counted, mut last) = (1, 0);
    places.map(move |range| {
        let line = match file.code {
            // Fast enough for a rule that asks for each comment on its own.
            Some(code) => code.source().tree.line(range.start as u32),
            None => {
                counted += file.text[last..range.start].matches('\n').count();
                last = range.start;
                counted
            }
        };
        TextHit {
            file: Arc::clone(file),
            line,
            range,
        }
    })
}

fn line_around(text: &str, at: usize, secrets: &[Range<usize>]) -> String {
    /// How much to look at on each side. Some files are one endless line.
    const MAX_LENGTH: usize = 500;

    let first = text.floor_char_boundary(at.saturating_sub(MAX_LENGTH));
    let last = text.floor_char_boundary(at + MAX_LENGTH);
    let start = text[first..at]
        .rfind('\n')
        .map_or(first, |end| first + end + 1);
    let end = text[at..last].find('\n').map_or(last, |end| at + end);
    let line = secrets::hide(text, start..end, secrets);
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}
