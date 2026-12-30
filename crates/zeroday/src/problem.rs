//! What a scan could not fully check.

use serde::Serialize;
use zeroday_ast::{File, Span, Tree, Unread, Why};

/// Something that was not fully checked.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Problem {
    /// The file it is about, or `.` for the whole project.
    pub path: String,
    pub what: String,
}

impl Problem {
    /// A problem with the project as a whole.
    pub fn anywhere(what: String) -> Self {
        Problem {
            path: ".".to_owned(),
            what,
        }
    }
}

/// The parts of a file that could not be fully read.
pub fn unread_parts(file: &File) -> Vec<Problem> {
    let parts = describe(&file.tree, &file.unread).into_iter();
    parts
        .map(|what| Problem {
            path: file.path.clone(),
            what,
        })
        .collect()
}

/// Says what is unread, with the lines.
pub fn describe(tree: &Tree, unread: &[Unread]) -> Vec<String> {
    let mut broken: Vec<(usize, usize)> = Vec::new();
    let mut deep = Vec::new();
    let mut other = Vec::new();
    let mut missing = Vec::new();
    let mut problems = Vec::new();
    let mut macros = Vec::new();
    let lines = |span: Span| {
        let last = span.end.saturating_sub(1).max(span.start);
        (tree.line(span.start), tree.line(last))
    };
    for unread in unread {
        match unread.why {
            Why::Macro(name) => {
                let text = format!("{} on line {}", tree.text(name), lines(name).0);
                // Several rules of one `macro_rules` can be unread.
                if macros.last() != Some(&text) {
                    macros.push(text);
                }
            }
            Why::TooDeep => deep.push(format!("line {}", lines(unread.span).0)),
            Why::OtherFile => other.push(format!("line {}", lines(unread.span).0)),
            Why::NotFound => missing.push(format!("line {}", lines(unread.span).0)),
            Why::TooSlow => problems.push("took too long to read".to_owned()),
            Why::TooManyNames => {
                problems.push("has too many imports to look up every name".to_owned());
            }
            Why::TooManyModules => {
                problems.push("is used by too many modules to look at each".to_owned());
            }
            Why::Syntax => {
                let (first, last) = lines(unread.span);
                match broken.last_mut() {
                    Some(previous) if first <= previous.1 + 1 => {
                        previous.1 = previous.1.max(last);
                    }
                    _ => broken.push((first, last)),
                }
            }
        }
    }
    let broken = broken.iter().map(|(first, last)| match first == last {
        true => format!("line {first}"),
        false => format!("lines {first} to {last}"),
    });
    for (what, places) in [
        ("could not read", broken.collect()),
        ("could not fully read the macro", macros),
        ("code is nested too deeply on", deep),
        ("loads code that is not in a .rs file on", other),
        ("needs a file that is not here on", missing),
    ] {
        if !places.is_empty() {
            problems.push(format!("{what} {}", list(places)));
        }
    }
    problems
}

/// Joins texts with commas. Only shows the first few.
pub fn list(mut items: Vec<String>) -> String {
    const SHOWN: usize = 5;
    if items.len() > SHOWN {
        let more = items.len() - SHOWN;
        items.truncate(SHOWN);
        items.push(format!("{more} more"));
    }
    items.join(", ")
}

/// Replaces letters that could confuse a terminal or another program.
pub fn printable(text: &str) -> String {
    let mut result = String::new();
    for letter in text.chars() {
        let is_odd = letter.is_control() || is_hidden(letter);
        match is_odd && letter != '\n' {
            true => result.extend(letter.escape_default()),
            false => result.push(letter),
        }
    }
    result
}

/// Letters that nobody sees. Some of them turn the text after them around. The action has
/// the same list.
fn is_hidden(letter: char) -> bool {
    matches!(letter, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// The same for a text that has to stay on one line, such as a file name.
pub fn one_line(text: &str) -> String {
    printable(text).replace('\n', "\\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::with_big_stacks;

    fn unread(code: &str) -> Vec<String> {
        let tree = zeroday_rust::read(code.to_owned());
        describe(&tree, tree.unread())
    }

    #[test]
    fn unread_parts_read_like_words() {
        assert_eq!(unread("fn f() {}"), Vec::<String>::new());
        assert_eq!(unread("fn f() { let x = 1 }"), ["could not read line 1"]);
        assert_eq!(
            unread("fn f() {\n choose! { a = b => c }\n}"),
            ["could not fully read the macro choose on line 2"]
        );
        assert_eq!(
            unread("macro_rules! m {\n (a) => { a => => b };\n (b) => { b => => c };\n}"),
            ["could not fully read the macro m on line 1"]
        );
        let deep = format!("fn f() {{ {}x{} }}", "(".repeat(300), ")".repeat(300));
        let result = with_big_stacks(|| unread(&deep));
        assert_eq!(result, ["code is nested too deeply on line 1"]);
    }

    #[test]
    fn broken_lines_stay_inside_the_file() {
        let problems = unread("fn a() {}\nfn b( {\n    x\n}\n");
        assert!(!problems[0].contains('5'), "{problems:?}");
    }

    #[test]
    fn a_long_list_is_cut() {
        let items = (1..=7).map(|n| n.to_string()).collect();
        assert_eq!(list(items), "1, 2, 3, 4, 5, 2 more");
    }

    #[test]
    fn control_letters_are_made_visible() {
        assert_eq!(printable("a\u{1b}[2Jé\n"), "a\\u{1b}[2Jé\n");
        assert_eq!(one_line("a\n::error"), "a\\n::error");
        // The end of this would come first on the screen.
        assert_eq!(printable("a\u{202e}sr.b"), "a\\u{202e}sr.b");
        assert_eq!(
            printable("a\u{200b}b, größe 日本"),
            "a\\u{200b}b, größe 日本"
        );
    }
}
