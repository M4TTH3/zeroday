//! What zeroday knows about a function on the inside, as text.
//!
//! Two versions of zeroday can report the same by luck. If this is the same too, they read the
//! code in the same way. See `bench/same.sh`.

use crate::{FileId, Kind, NodeId, Place, Project, Tree};

/// How much to write down about each function.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Inner {
    /// Nothing at all.
    #[default]
    Nothing,
    /// A short code, which is only the same for the same text. There can be a million functions.
    Codes,
    /// The text itself, for the functions that start on this line.
    At(FileId, usize),
}

impl Inner {
    /// The text about a function, or its code. `None` if nobody asked.
    pub fn of(
        self,
        project: &Project,
        function: Place,
        text: impl FnOnce() -> String,
    ) -> Option<String> {
        match self {
            Inner::Nothing => None,
            Inner::Codes => Some(format!("{:016x}", short_code(&text()))),
            Inner::At(file, line) => {
                let tree = &project.file(file).tree;
                let is_it = function.file == file && line_of(tree, function.node) == line;
                is_it.then(text)
            }
        }
    }
}

/// FNV-1a. The hash of the standard library can be another one with the next version of Rust.
fn short_code(text: &str) -> u64 {
    let start = 0xcbf2_9ce4_8422_2325;
    text.bytes().fold(start, |code: u64, byte| {
        (code ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    })
}

fn line_of(tree: &Tree, node: NodeId) -> usize {
    tree.line(tree.node(node).span.start)
}

/// The type of each piece of code in a function, and what each call can go to.
pub fn types_in_text(project: &Project, function: Place) -> String {
    let tree = &project.file(function.file).tree;
    let mut lines = String::new();
    for node in tree.inside(function.node) {
        let place = Place { node, ..function };
        if let Some(ty) = project.type_of(place) {
            lines += &format!("{} is {ty:?}\n", name_in_text(tree, node));
        }
        if matches!(tree.kind(node), Kind::Call { .. } | Kind::MethodCall { .. }) {
            let targets = project.calls().targets_of_call(project, place);
            let functions = targets.functions.iter().map(|at| {
                let file = project.file(at.file);
                format!(" {}:{}", file.path, name_in_text(&file.tree, at.node))
            });
            let mut functions: Vec<String> = functions.collect();
            functions.sort_unstable();
            if !functions.is_empty() {
                let sure = targets.certainty;
                let functions = functions.concat();
                lines += &format!("{} runs {sure:?}{functions}\n", name_in_text(tree, node));
            }
        }
    }
    lines
}

/// Names some code by its line, its place, its kind and how it starts. Two pieces can be at the
/// same place, such as a block and the only value in it.
pub fn name_in_text(tree: &Tree, node: NodeId) -> String {
    const LENGTH: usize = 30;

    let span = tree.node(node).span;
    let code = tree.text(span).chars().take(LENGTH);
    let code: String = code
        .map(|letter| match letter.is_whitespace() {
            true => ' ',
            false => letter,
        })
        .collect();
    let kind = format!("{:?}", tree.kind(node));
    let kind = kind.split(|letter: char| !letter.is_alphanumeric()).next();
    let kind = kind.unwrap_or_default();
    let line = tree.line(span.start);
    format!("{line}@{}..{} {kind} `{code}`", span.start, span.end)
}
