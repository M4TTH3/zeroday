//! Reads Rust source code into a tree that can be searched.
//!
//! This crate wraps tree-sitter, so the rest of zeroday never uses it directly.
//! Code inside macros is not looked at yet.

use tree_sitter::{Node, Parser, Tree};

/// Longer code is cut off before it is shown to a person.
const MAX_CODE_LENGTH: usize = 200;

/// Only the start of a very long call is used to tell it apart from others.
const MAX_TOKENS_LENGTH: usize = 4_000;

/// Real code stays below 150 levels. Deeper files are made to slow us down.
const MAX_DEPTH: usize = 500;

/// The code is nested so deeply that reading it would take too long.
#[derive(Debug, PartialEq)]
pub struct TooDeep;

/// One Rust file, read into a tree.
pub struct RustFile {
    text: String,
    tree: Tree,
}

/// A call such as `cache.get(id).unwrap()`.
#[derive(Debug, PartialEq)]
pub struct MethodCall {
    /// The line that holds the method's name, counted from 1.
    pub line: usize,
    /// The call as written, cut short if it is very long.
    pub code: String,
    /// The call without comments and layout, so formatting does not change it.
    /// Also cut short if it is very long.
    pub tokens: String,
    /// Where the call is, such as `Cache::show`. Empty outside of any function.
    pub inside: String,
}

impl RustFile {
    /// Reads a file. This works even when part of the code is broken.
    pub fn parse(text: String) -> Result<Self, TooDeep> {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_rust::LANGUAGE.into())
            .expect("the grammar and tree-sitter versions match");
        let tree = parser
            .parse(&text, None)
            .expect("parsing only stops early when asked to");
        let mut depth = 0;
        walk(tree.root_node(), |_, level| {
            depth = level;
            if depth > MAX_DEPTH {
                Next::Stop
            } else {
                Next::Children
            }
        });
        if depth > MAX_DEPTH {
            return Err(TooDeep);
        }
        Ok(RustFile { text, tree })
    }

    /// The parts that could not be read, as first and last line.
    pub fn broken_lines(&self) -> Vec<(usize, usize)> {
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        if !self.tree.root_node().has_error() {
            return ranges;
        }
        walk(self.tree.root_node(), |node, _| {
            if !node.is_error() && !node.is_missing() {
                return Next::Children;
            }
            let (first, last) = (line_of(node), node.end_position().row + 1);
            match ranges.last_mut() {
                Some(previous) if first <= previous.1 + 1 => previous.1 = previous.1.max(last),
                _ => ranges.push((first, last)),
            }
            Next::Skip
        });
        ranges
    }

    /// Every call to a method with this name, from top to bottom.
    pub fn method_calls(&self, name: &str) -> Vec<MethodCall> {
        let mut calls = Vec::new();
        // The named items around the current node, each with its depth. Asking
        // tree-sitter for parents instead is very slow in deeply nested code.
        let mut around: Vec<(usize, String)> = Vec::new();
        walk(self.tree.root_node(), |node, depth| {
            while around.last().is_some_and(|&(outer, _)| outer >= depth) {
                around.pop();
            }
            if let Some(item) = self.item_name(node) {
                around.push((depth, item));
            }
            if let Some(method) = called_method(node)
                && self.text_of(method) == name
            {
                let names: Vec<&str> = around.iter().map(|(_, name)| &**name).collect();
                calls.push(MethodCall {
                    line: line_of(method),
                    code: shorten(self.text_of(node)),
                    tokens: self.tokens_of(node),
                    inside: names.join("::"),
                });
            }
            Next::Children
        });
        calls.sort_by_key(|call| call.line);
        calls
    }

    fn text_of(&self, node: Node) -> &str {
        &self.text[node.byte_range()]
    }

    fn tokens_of(&self, node: Node) -> String {
        let mut tokens = String::new();
        walk(node, |part, _| {
            if matches!(part.kind(), "line_comment" | "block_comment") {
                return Next::Skip;
            }
            if part.child_count() == 0 {
                if !tokens.is_empty() {
                    tokens.push(' ');
                }
                let token = self.text_of(part);
                let space = MAX_TOKENS_LENGTH.saturating_sub(tokens.len());
                tokens.push_str(&token[..token.floor_char_boundary(space)]);
            }
            if tokens.len() < MAX_TOKENS_LENGTH {
                Next::Children
            } else {
                Next::Stop
            }
        });
        tokens
    }

    /// The name of a function, module, trait or `impl` block.
    fn item_name(&self, node: Node) -> Option<String> {
        let field = |name| {
            node.child_by_field_name(name)
                .map(|n| shorten(self.text_of(n)))
        };
        match node.kind() {
            "function_item" | "mod_item" | "trait_item" => field("name"),
            "impl_item" => field("type").map(|own| match field("trait") {
                Some(from) => format!("<{own} as {from}>"),
                None => own,
            }),
            _ => None,
        }
    }
}

/// The name in `value.name(...)`, if this node is such a call.
fn called_method(node: Node) -> Option<Node> {
    if node.kind() != "call_expression" {
        return None;
    }
    let target = node.child_by_field_name("function")?;
    if target.kind() != "field_expression" {
        return None;
    }
    target.child_by_field_name("field")
}

enum Next {
    Children,
    Skip,
    Stop,
}

/// Visits a node and everything in it, from top to bottom, with its depth.
/// It does not call itself, so deeply nested code cannot overflow the stack.
fn walk<'tree>(start: Node<'tree>, mut visit: impl FnMut(Node<'tree>, usize) -> Next) {
    let mut cursor = start.walk();
    let mut depth = 0;
    loop {
        match visit(cursor.node(), depth) {
            Next::Children if cursor.goto_first_child() => {
                depth += 1;
                continue;
            }
            Next::Children | Next::Skip => {}
            Next::Stop => return,
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
            depth -= 1;
        }
    }
}

fn line_of(node: Node) -> usize {
    node.start_position().row + 1
}

fn shorten(code: &str) -> String {
    match code.char_indices().nth(MAX_CODE_LENGTH) {
        Some((end, _)) => format!("{}...", &code[..end]),
        None => code.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calls(code: &str) -> Vec<MethodCall> {
        RustFile::parse(code.to_owned())
            .unwrap()
            .method_calls("unwrap")
    }

    #[test]
    fn a_call_knows_where_it_is() {
        let code = "mod a {\n impl Cache {\n fn show() {\n x.unwrap();\n } } }";
        assert_eq!(
            calls(code),
            [MethodCall {
                line: 4,
                code: "x.unwrap()".into(),
                tokens: "x . unwrap ( )".into(),
                inside: "a::Cache::show".into(),
            }]
        );
    }

    #[test]
    fn a_trait_is_part_of_the_path() {
        let found = calls("impl Show for Cache { fn show() { x.unwrap(); } }");
        assert_eq!(found[0].inside, "<Cache as Show>::show");
    }

    #[test]
    fn the_path_ends_with_its_item() {
        let found = calls("mod a { fn b() {} } fn c() { x.unwrap(); }");
        assert_eq!(found[0].inside, "c");
    }

    #[test]
    fn code_outside_a_function_has_an_empty_path() {
        assert_eq!(calls("static A: u8 = B.unwrap();")[0].inside, "");
    }

    #[test]
    fn a_long_chain_reports_the_line_of_the_method() {
        let found = calls("fn f() {\n a\n .b()\n .unwrap();\n}");
        assert_eq!(found[0].line, 4);
    }

    #[test]
    fn tokens_leave_out_comments_and_layout() {
        let plain = calls("fn f() { a(1, \"x y\").unwrap(); }");
        let spread = calls("fn f() { a( 1, // one\n \"x y\" )\n .unwrap(); }");
        assert_eq!(plain[0].tokens, spread[0].tokens);
        assert!(plain[0].tokens.contains("x y"));
    }

    #[test]
    fn long_code_is_cut_between_letters() {
        let found = calls(&format!("fn f() {{ \"{}\".unwrap(); }}", "é".repeat(500)));
        assert_eq!(found[0].code.chars().count(), MAX_CODE_LENGTH + 3);
        assert!(found[0].code.ends_with("..."));
    }

    #[test]
    fn very_long_code_has_limited_tokens() {
        let found = calls(&format!("fn f() {{ [{}].unwrap(); }}", "1,".repeat(5_000)));
        assert!(found[0].tokens.len() <= MAX_TOKENS_LENGTH);
    }

    #[test]
    fn good_code_has_no_broken_lines() {
        let file = RustFile::parse("fn f() {}".into()).unwrap();
        assert_eq!(file.broken_lines(), []);
    }

    #[test]
    fn broken_lines_are_found() {
        let file = RustFile::parse("fn a() {}\nfn b( {\nfn c() {}\n".into()).unwrap();
        let broken = file.broken_lines();
        assert!(!broken.is_empty());
        assert!(broken.iter().all(|&(first, last)| first >= 2 && last <= 4));
    }

    #[test]
    fn very_deep_code_is_refused() {
        let nested = |depth| format!("fn f() {{ {}x{} }}", "(".repeat(depth), ")".repeat(depth));
        assert!(RustFile::parse(nested(400)).is_ok());
        assert_eq!(RustFile::parse(nested(50_000)).err(), Some(TooDeep));
    }
}
