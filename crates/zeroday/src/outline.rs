//! Shows some code the way a rule sees it.

use std::path::Path;

use anyhow::{Context, Result, bail};
use zeroday_ast::{Kind, NodeId, Span, Tree};

use crate::files;
use crate::problem::describe;

/// Some code as a tree.
pub struct Outline {
    /// One text for each function, type or statement.
    pub parts: Vec<String>,
    /// What could not be read.
    pub problems: Vec<String>,
}

/// Reads some code, or a file such as `src/main.rs`. With `src/main.rs:12`, only the code
/// on that line.
pub fn outline(code: &str) -> Result<Outline> {
    let Some((path, line)) = file_in(code) else {
        return Ok(of_code(code));
    };
    let read = files::read_any(Path::new(path)).map_err(anyhow::Error::from);
    let text = read.and_then(|(bytes, _)| Ok(String::from_utf8(bytes)?));
    let tree = zeroday_rust::read(text.with_context(|| format!("cannot open {path}"))?);
    let nodes = match line {
        None => children(&tree, tree.root()),
        Some(line) => on_line(&tree, line),
    };
    if let (Some(line), true) = (line, nodes.is_empty()) {
        bail!("line {line} has no code");
    }
    Ok(show(&tree, &nodes))
}

/// The path and the line, if this names a file. `a.rs` could also be a field, but nobody
/// needs to look at that.
fn file_in(code: &str) -> Option<(&str, Option<usize>)> {
    let with_line = code.rsplit_once(':');
    let with_line = with_line.and_then(|(path, line)| Some((path, Some(line.parse().ok()?))));
    let (path, line) = with_line.unwrap_or((code, None));
    let is_file = path.ends_with(".rs") && !path.contains(char::is_whitespace);
    is_file.then_some((path, line))
}

/// Most code that people ask about is a part of a function, such as `text[..200]`.
fn of_code(code: &str) -> Outline {
    let inside = zeroday_rust::read(format!("fn f() {{ {code}\n}}"));
    if let [function] = children(&inside, inside.root())[..]
        && let Kind::Function {
            body: Some(body), ..
        } = *inside.kind(function)
        && inside.unread().is_empty()
    {
        return show(&inside, &children(&inside, body));
    }
    let file = zeroday_rust::read(code.to_owned());
    show(&file, &children(&file, file.root()))
}

fn show(tree: &Tree, nodes: &[NodeId]) -> Outline {
    Outline {
        parts: nodes.iter().map(|&node| tree.outline(node)).collect(),
        problems: describe(tree, tree.unread()),
    }
}

fn children(tree: &Tree, node: NodeId) -> Vec<NodeId> {
    let mut children = Vec::new();
    tree.each_child(node, &mut |child| children.push(child));
    children
}

/// The code on a line. If it starts or ends on another line, this is all of it.
fn on_line(tree: &Tree, line: usize) -> Vec<NodeId> {
    let starts = tree.line_starts();
    let start = line.checked_sub(1).and_then(|line| starts.get(line));
    let end = starts.get(line).copied().unwrap_or(u32::MAX);
    let tokens = start.map_or(&[][..], |&start| tree.tokens(Span { start, end }));
    // The end of a statement is not part of its code.
    let is_code = |token: &&Span| !matches!(tree.text(**token), ";" | ",");
    let (Some(first), Some(last)) = (tokens.first(), tokens.iter().rfind(is_code)) else {
        return Vec::new();
    };
    let (start, end) = (first.start, last.end);
    let node = tree.node_at(Span { start, end });
    let span = |node| tree.node(node).span;
    // In a file or a function, only what is on the line and not everything around it.
    if node == tree.root() || span(node).start < start && span(node).end > end {
        let mut parts = children(tree, node);
        parts.retain(|&part| span(part).start < end && span(part).end > start);
        if !parts.is_empty() {
            return parts;
        }
    }
    vec![node]
}
