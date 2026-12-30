//! Wraps tree-sitter, so nothing else has to deal with it.

use std::ops::ControlFlow;
use std::sync::LazyLock;
use std::time::Duration;

use tree_sitter::{Language, Node, ParseOptions, ParseState, Tree};

use crate::clock::thread_time;
use crate::translate::skip_space_and_comments;

/// The Rust grammar.
pub static RUST: LazyLock<Language> = LazyLock::new(|| tree_sitter_rust::LANGUAGE.into());

/// Parses one file, and the macros in it.
pub struct Parser {
    parser: tree_sitter::Parser,
    /// In the time of this thread.
    stop_at: Duration,
}

impl Parser {
    /// Some odd code would take hours, so all parsing for one file has a limit.
    pub fn with_limit(limit: Duration) -> Self {
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&RUST)
            .expect("the grammar and tree-sitter versions match");
        let stop_at = thread_time() + limit;
        Parser { parser, stop_at }
    }

    /// Parses code. This works even when part of it is broken. Gives `None` if
    /// the time is up.
    pub fn parse(&mut self, text: &str) -> Option<Tree> {
        let tree = self.parse_as_written(text)?;
        Some(self.with_values(tree, text))
    }

    /// Parses code again if the grammar did not see the value after a `..` or a `break`. If
    /// there is no time for that, the tree stays as it is.
    pub fn with_values(&mut self, tree: Tree, text: &str) -> Tree {
        let plain = with_plain_signs(&tree, text);
        let again = plain.and_then(|plain| self.parse_as_written(&plain));
        again.unwrap_or(tree)
    }

    /// Parses code, with the mistakes that the grammar makes.
    pub fn parse_as_written(&mut self, text: &str) -> Option<Tree> {
        let mut check_time = |_: &ParseState| match thread_time() < self.stop_at {
            true => ControlFlow::Continue(()),
            false => ControlFlow::Break(()),
        };
        let options = ParseOptions::new().progress_callback(&mut check_time);
        let mut read = |from: usize, _| &text.as_bytes()[from.min(text.len())..];
        let tree = self
            .parser
            .parse_with_options(&mut read, None, Some(options));
        if tree.is_none() {
            // Otherwise the next call would go on where this one stopped.
            self.parser.reset();
        }
        tree
    }
}

/// The grammar has no `..=b`. It also reads `..*b` and `break *b` as if they were `a * b`,
/// but it does know `..b` and `break !b`. So this writes them like that, and every letter
/// keeps its place. Gives `None` if nothing has to change.
fn with_plain_signs(tree: &Tree, text: &str) -> Option<String> {
    if !["..", "break", "return"]
        .iter()
        .any(|word| text.contains(word))
    {
        return None;
    }
    let mut plain = text.as_bytes().to_vec();
    walk(tree.root_node(), |node| {
        let end = node.end_byte();
        match node.kind() {
            "range_expression" if last_child(node).is_some_and(|last| last.kind() == "..") => {
                let is_equal = text[end..].starts_with('=');
                if is_equal {
                    plain[end] = b' ';
                }
                write_plain_signs(&mut plain, text, end + usize::from(is_equal));
            }
            "break_expression" | "return_expression" if children(node).is_empty() => {
                write_plain_signs(&mut plain, text, end);
            }
            _ => {}
        }
        Next::Children
    });
    let plain = String::from_utf8(plain).ok()?;
    (plain != text).then_some(plain)
}

/// Writes a `!` for all signs in front of the value that starts at `at`.
fn write_plain_signs(plain: &mut [u8], text: &str, at: usize) {
    let mut rest = skip_space_and_comments(&text[at..]);
    while let Some(after) = rest.strip_prefix(['&', '*', '-']) {
        plain[text.len() - rest.len()] = b'!';
        let next = skip_space_and_comments(after);
        rest = match after_mut(next) {
            Some(after) if rest.starts_with('&') => {
                plain[text.len() - next.len()..][..3].fill(b' ');
                skip_space_and_comments(after)
            }
            _ => next,
        };
    }
}

/// What comes after the word `mut`, if the text starts with it.
pub fn after_mut(text: &str) -> Option<&str> {
    let after = text.strip_prefix("mut")?;
    let is_longer = after.starts_with(|c: char| c == '_' || c.is_alphanumeric());
    (!is_longer).then_some(after)
}

pub enum Next {
    Children,
    Skip,
}

/// Visits a node and everything in it, from top to bottom.
/// It does not call itself, so deeply nested code cannot overflow the stack.
pub fn walk<'t>(start: Node<'t>, mut visit: impl FnMut(Node<'t>) -> Next) {
    let mut cursor = start.walk();
    loop {
        if matches!(visit(cursor.node()), Next::Children) && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

pub fn is_comment(node: Node) -> bool {
    matches!(node.kind(), "line_comment" | "block_comment")
}

/// The children that matter. Leaves out comments, punctuation, lifetimes and
/// words such as `pub` and `mut`.
pub fn children<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|child| {
            !child.is_extra()
                && !matches!(
                    child.kind(),
                    "lifetime"
                        | "label"
                        | "mutable_specifier"
                        | "visibility_modifier"
                        | "function_modifiers"
                        | "extern_modifier"
                        | "for_lifetimes"
                        | "shebang"
                        | "empty_statement"
                )
        })
        .collect()
}

fn last_child(node: Node) -> Option<Node> {
    let last = node.child_count().checked_sub(1)?;
    node.child(last)
}

/// The first direct child of a kind.
pub fn child<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).find(|c| c.kind() == kind)
}

/// Whether a `tuple_type` is `(A)`, which means the same as `A`.
pub fn is_only_brackets(node: Node) -> bool {
    child(node, ",").is_none() && children(node).len() == 1
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn slow_code_is_stopped() {
        let text = "r#\"".repeat(100_000);
        let start = Instant::now();
        let mut parser = Parser::with_limit(Duration::from_millis(50));
        assert!(parser.parse(&text).is_none());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn code_is_still_read_without_time_for_its_signs() {
        let text = "t[..=1];".repeat(10_000);
        let mut parser = Parser::with_limit(Duration::from_secs(60));
        let tree = parser.parse_as_written(&text).unwrap();
        let mut late = Parser::with_limit(Duration::ZERO);
        assert!(late.parse_as_written(&text).is_none());
        let kept = late.with_values(tree.clone(), &text);
        assert_eq!(kept.root_node().to_sexp(), tree.root_node().to_sexp());
    }
}
