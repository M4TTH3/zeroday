use globset::GlobBuilder;
use regex::Regex;
use zeroday_ast::{Project, Span};

/// Files as plain text. The scanner reads them only when a rule asks.
pub trait Texts: Sync {
    /// The paths of all files in the project.
    fn paths(&self) -> &[String];

    /// Reads a file. Gives `None` if it is not text.
    fn read(&self, path: &str) -> Option<String>;
}

/// A place where a text was found.
#[derive(Clone, Debug, PartialEq)]
pub struct TextHit {
    pub(crate) file: String,
    pub(crate) line: usize,
    pub(crate) matched: String,
    pub(crate) whole_line: String,
    pub(crate) is_test: bool,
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

pub fn find(project: &Project, texts: &dyn Texts, files: &str, pattern: &str) -> Vec<TextHit> {
    let glob = GlobBuilder::new(files)
        // `a/*.sql` does not go into folders of `a`. `a/**/*.sql` does.
        .literal_separator(true)
        .build()
        .unwrap_or_else(|error| panic!("bad file pattern: {error}"))
        .compile_matcher();
    let pattern = Regex::new(pattern).unwrap_or_else(|error| panic!("bad text pattern: {error}"));

    let mut hits = Vec::new();
    for path in texts.paths().iter().filter(|path| glob.is_match(path)) {
        let Some(text) = texts.read(path) else {
            continue;
        };
        let code = project.find(path);
        let (mut line, mut counted) = (1, 0);
        for found in pattern.find_iter(&text) {
            line += text[counted..found.start()].matches('\n').count();
            counted = found.start();
            let start = text[..found.start()].rfind('\n').map_or(0, |at| at + 1);
            let span = Span {
                start: found.start() as u32,
                end: found.end() as u32,
            };
            hits.push(TextHit {
                is_test: code.is_some_and(|code| code.is_test_at(span)),
                file: path.clone(),
                line,
                matched: found.as_str().to_owned(),
                whole_line: text[start..].lines().next().unwrap_or("").to_owned(),
            });
        }
    }
    hits
}
