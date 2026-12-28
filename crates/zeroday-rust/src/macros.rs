//! Reads the code inside macros.
//!
//! The parser sees `format!("{}", x.unwrap())` as loose words. So we take what
//! is between the brackets and parse it again as the arguments of a call. If
//! that fails, we try it as a block of statements.

use tree_sitter::{Node, Tree as Parsed};
use zeroday_ast::{Kind, Literal, NodeId, Span, Unread, Why};

use crate::parser::{child, children};
use crate::translate::Translator;

/// Macros can be inside each other. Each level is parsed again, so there has
/// to be a limit.
const MAX_LEVELS: usize = 16;

impl Translator<'_> {
    pub fn macro_call(&mut self, node: Node) -> NodeId {
        let Some(name) = node.child_by_field_name("macro") else {
            let kind = crate::translate::other(node, Vec::new());
            return self.add(node, kind);
        };
        let mut args = Vec::new();
        if let Some(body) = child(node, "token_tree") {
            let was_read;
            (args, was_read) = self.macro_body(self.span(name), self.span(body));
            self.add_names_in_text(&mut args);
            if !was_read {
                self.out.mark_unread(Unread {
                    span: self.span(node),
                    why: Why::Macro(self.span(name)),
                });
            }
        }
        if self.text(name) == "include" {
            self.note_other_file(node, &args);
        }
        let path = self.any(name);
        self.add(node, Kind::Macro { path, args })
    }

    pub fn attribute(&mut self, item: Node) -> NodeId {
        let attribute = child(item, "attribute").unwrap_or(item);
        let mut args = Vec::new();
        if let Some(value) = attribute.child_by_field_name("value") {
            args.push(self.any(value));
        }
        let Some(&path) = children(attribute).first() else {
            return self.missing(item);
        };
        if let Some(body) = attribute.child_by_field_name("arguments") {
            args.extend(self.macro_body(self.span(path), self.span(body)).0);
        }
        if self.text(path) == "path" {
            self.note_other_file(item, &args);
        }
        let path = self.any(path);
        self.add(item, Kind::Attribute { path, args })
    }

    /// `include!("code.txt")` loads code from a file we do not scan.
    fn note_other_file(&mut self, node: Node, args: &[NodeId]) {
        let is_other = args.iter().any(|&arg| {
            let text = self.source(self.out.span(arg));
            *self.out.kind(arg) == Kind::Literal(Literal::Text)
                && !text.trim_end_matches(['"', '#']).ends_with(".rs")
        });
        if is_other {
            self.out.mark_unread(Unread {
                span: self.span(node),
                why: Why::OtherFile,
            });
        }
    }

    /// Reads what is between the brackets of a macro. Also says if that worked,
    /// because broken code still gives the parts that could be read.
    fn macro_body(&mut self, name: Span, brackets: Span) -> (Vec<NodeId>, bool) {
        let inside = Span {
            start: brackets.start + 1,
            end: (brackets.end - 1).max(brackets.start + 1),
        };
        let body = self.source(inside);
        if body.trim().is_empty() {
            return (Vec::new(), true);
        }
        if self.macro_level == MAX_LEVELS {
            return (Vec::new(), false);
        }

        let is_matches = self.source(name).ends_with("matches");
        let as_match = if is_matches { pattern_test(body) } else { None };
        let attempts = [
            as_match,
            Some(("m(", body.to_owned(), ");")),
            Some(("{", body.to_owned(), "}")),
        ];
        let mut best: Option<(Parsed, i64)> = None;
        for (before, body, after) in attempts.into_iter().flatten() {
            let Some(parsed) = self.parser.parse(&format!("{before}{body}{after}")) else {
                break;
            };
            let is_good = !parsed.root_node().has_error();
            if is_good || best.is_none() {
                best = Some((parsed, i64::from(inside.start) - before.len() as i64));
            }
            if is_good {
                break;
            }
        }
        let Some((parsed, shift)) = best else {
            return (Vec::new(), false);
        };
        let outer = std::mem::replace(&mut self.shift, shift);
        self.macro_level += 1;
        let args = self.macro_args(parsed.root_node());
        self.macro_level -= 1;
        self.shift = outer;
        (args, !parsed.root_node().has_error())
    }

    fn macro_args(&mut self, root: Node) -> Vec<NodeId> {
        let statement = root.named_child(0);
        let whole = match statement {
            Some(only) if root.named_child_count() == 1 => {
                match only.kind() == "expression_statement" {
                    true => only.named_child(0),
                    false => Some(only),
                }
            }
            _ => None,
        };
        let Some(whole) = whole else {
            return self.list(children(root));
        };
        let Some(args) = whole.child_by_field_name("arguments") else {
            return vec![self.any(whole)];
        };
        let mut result = Vec::new();
        for arg in children(args) {
            // In `println!("{x}", x = 5)`, the `x =` is only a label.
            let label = arg.child_by_field_name("left").filter(|left| {
                arg.kind() == "assignment_expression" && left.kind() == "identifier"
            });
            result.push(match (label, arg.child_by_field_name("right")) {
                (Some(label), Some(value)) => {
                    let value = self.any(value);
                    let name = self.span(label);
                    self.add(arg, Kind::Named { name, value })
                }
                _ => self.any(arg),
            });
        }
        result
    }

    /// Adds the variables in a text such as `"hello {name}"`. Only the first
    /// text can be a format string.
    fn add_names_in_text(&mut self, args: &mut Vec<NodeId>) {
        let is_text = |arg: &&NodeId| *self.out.kind(**arg) == Kind::Literal(Literal::Text);
        let Some(&format) = args.iter().find(is_text) else {
            return;
        };
        let span = self.out.span(format);
        let labels: Vec<&str> = args
            .iter()
            .filter_map(|&arg| match self.out.kind(arg) {
                Kind::Named { name, .. } => Some(self.source(*name)),
                _ => None,
            })
            .collect();
        for name in names_in_text(self.source(span)) {
            if labels.contains(&name.1) {
                continue;
            }
            let start = span.start + name.0 as u32;
            let span = Span {
                start,
                end: start + name.1.len() as u32,
            };
            let path = Kind::Path {
                segments: vec![span],
                types: Vec::new(),
            };
            args.push(self.out.add(path, span));
        }
    }
}

/// Turns `x, Some(_) if y` into a `match`, which has the same meaning. The comma
/// becomes a bracket, so every other letter keeps its place.
fn pattern_test(body: &str) -> Option<(&'static str, String, &'static str)> {
    let mut depth = 0;
    let comma = body.char_indices().find(|&(_, letter)| {
        match letter {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        letter == ',' && depth == 0
    })?;
    let mut body = body.trim_end().trim_end_matches(',').to_owned();
    if comma.0 >= body.len() {
        return None;
    }
    body.replace_range(comma.0..=comma.0, "{");
    Some(("match ", body, " => {} }"))
}

/// Finds `name` in `{name}` and `{name:?}`, and `width` in `{:width$}`.
/// Each comes with its place in the text.
fn names_in_text(text: &str) -> Vec<(usize, &str)> {
    let mut names = Vec::new();
    let mut from = 0;
    while let Some(open) = text[from..].find('{').map(|at| from + at) {
        if text[open + 1..].starts_with('{') {
            from = open + 2;
            continue;
        }
        let Some(close) = text[open..].find('}').map(|at| open + at) else {
            break;
        };
        from = close + 1;
        // `\u{e9}` is a letter, not a name.
        if text[..open].ends_with("\\u") && !text.starts_with('r') {
            continue;
        }
        let inside = &text[open + 1..close];
        let (name, style) = match inside.split_once(':') {
            Some((name, style)) => (name, style),
            None => (inside, ""),
        };
        if is_name(name) {
            names.push((open + 1, name));
        }
        let style_start = close - style.len();
        for (dollar, _) in style.match_indices('$') {
            let start = style[..dollar]
                .rfind(|c: char| !c.is_alphanumeric() && c != '_')
                .map_or(0, |at| at + 1);
            if is_name(&style[start..dollar]) {
                names.push((style_start + start, &style[start..dollar]));
            }
        }
    }
    names
}

fn is_name(text: &str) -> bool {
    text.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}
