use std::ops::Range;

use globset::GlobBuilder;
use regex::Regex;
use zeroday_ast::{FileId, Place, Span};

use crate::code::shorten;
use crate::findings::place_name;
use crate::{Code, Sources, secrets};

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
pub struct TextHit {
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) matched: String,
    /// The same without secrets, cut off if it is long.
    pub(crate) shown: String,
    pub(crate) function: String,
    pub(crate) signature: String,
    pub(crate) is_test: bool,
    pub(crate) range: Range<usize>,
}

impl TextHit {
    /// The path of the file.
    pub fn file(&self) -> &str {
        &self.file
    }

    /// The line the text starts on, counted from 1.
    pub fn line(&self) -> usize {
        self.line
    }

    /// The text that was found.
    pub fn text(&self) -> &str {
        &self.matched
    }
}

pub fn find(sources: &Sources, files: &str, pattern: &str) -> Vec<TextHit> {
    let glob = GlobBuilder::new(files)
        // `a/*.sql` does not go into folders of `a`. `a/**/*.sql` does.
        .literal_separator(true)
        .build()
        .unwrap_or_else(|error| panic!("bad file pattern: {error}"))
        .compile_matcher();
    let pattern = Regex::new(pattern).unwrap_or_else(|error| panic!("bad text pattern: {error}"));

    let mut hits = Vec::new();
    for path in sources.texts().paths().iter().filter(|p| glob.is_match(p)) {
        let Some(text) = sources.texts().read(path) else {
            continue;
        };
        let mut found = pattern
            .find_iter(&text)
            .map(|found| found.range())
            .peekable();
        if found.peek().is_none() {
            continue;
        }
        let code = sources.project().find(path);
        let file = File {
            path,
            text: &text,
            secrets: &match code {
                Some(file) => sources.secrets(file).to_vec(),
                None => secrets::find(&text),
            },
            code: code.map(|file| (sources, file)),
        };
        hits.extend(file.hits(found));
    }
    hits
}

pub fn comments(sources: &Sources, id: FileId) -> Vec<TextHit> {
    let code = sources.project().file(id);
    let file = File {
        path: &code.path,
        text: code.tree.source(),
        secrets: sources.secrets(id),
        code: Some((sources, id)),
    };
    let comments = code.tree.comments().iter();
    file.hits(comments.map(|c| c.start as usize..c.end as usize))
        .collect()
}

struct File<'a> {
    path: &'a str,
    text: &'a str,
    secrets: &'a [Range<usize>],
    /// The same file as a tree, if it is Rust.
    code: Option<(&'a Sources<'a>, FileId)>,
}

impl File<'_> {
    /// Turns places into hits. They have to be in order.
    fn hits(&self, places: impl Iterator<Item = Range<usize>>) -> impl Iterator<Item = TextHit> {
        let (mut line, mut counted) = (1, 0);
        places.map(move |range| {
            line += self.text[counted..range.start].matches('\n').count();
            counted = range.start;
            let around = self.code.map(|(sources, file)| {
                let tree = &sources.project().file(file).tree;
                let node = tree.node_at(Span {
                    start: range.start as u32,
                    end: range.end as u32,
                });
                let place = Place { file, node };
                Code { sources, place }
            });
            TextHit {
                file: self.path.to_owned(),
                line,
                matched: self.text[range.clone()].to_owned(),
                shown: shorten(self.text, range.clone(), self.secrets),
                function: around.map_or(String::new(), place_name),
                signature: line_around(self.text, range.start, self.secrets),
                is_test: around.is_some_and(Code::is_test),
                range,
            }
        })
    }
}

/// The line around a match, without the spaces that come and go with layout. A
/// new match on another line does not change it, so it is good for an ID.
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
