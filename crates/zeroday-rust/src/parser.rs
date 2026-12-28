//! Wraps tree-sitter, so nothing else has to deal with it.

use std::ops::ControlFlow;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use tree_sitter::{Language, Node, ParseOptions, ParseState, Tree};

/// The Rust grammar.
pub static RUST: LazyLock<Language> = LazyLock::new(|| tree_sitter_rust::LANGUAGE.into());

/// Parses one file, and the macros in it.
pub struct Parser {
    parser: tree_sitter::Parser,
    stop_at: Instant,
}

impl Parser {
    /// Some odd code would take hours, so all parsing for one file has a limit.
    pub fn with_limit(limit: Duration) -> Self {
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&RUST)
            .expect("the grammar and tree-sitter versions match");
        let stop_at = Instant::now() + limit;
        Parser { parser, stop_at }
    }

    /// Parses code. This works even when part of it is broken. Gives `None` if
    /// the time is up.
    pub fn parse(&mut self, text: &str) -> Option<Tree> {
        let mut check_time = |_: &ParseState| match Instant::now() < self.stop_at {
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
    use super::*;

    #[test]
    fn slow_code_is_stopped() {
        let text = "r#\"".repeat(100_000);
        let start = Instant::now();
        let mut parser = Parser::with_limit(Duration::from_millis(50));
        assert!(parser.parse(&text).is_none());
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
