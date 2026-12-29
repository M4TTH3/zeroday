//! Reads the branches of `select!`, which waits for several things at once.

use std::ops::Range;

use tree_sitter::Node;
use zeroday_ast::NodeId;

use crate::parser::is_comment;
use crate::translate::Translator;

/// A branch as normal Rust. Every letter of `text` is at the same place as in the
/// macro, so only what comes before it is new.
struct Branch {
    before: &'static str,
    text: String,
    place: Range<usize>,
}

impl Translator<'_> {
    /// Reads `x = a() => b(x)` like `if let x = a() { b(x) }`. In the macro of
    /// `crossbeam`, `recv(a) -> x => b(x)` is a `match`. Gives `None` if a branch is
    /// something else.
    pub fn select(&mut self, group: Node) -> Option<Vec<NodeId>> {
        let mut cursor = group.walk();
        let all: Vec<Node> = group.children(&mut cursor).collect();
        let parts = all.get(1..all.len().checked_sub(1)?)?.iter().copied();
        let parts: Vec<Node> = parts.filter(|part| !is_comment(*part)).collect();
        let mut rest = match &parts[..] {
            [first, end, rest @ ..] if self.text(*first) == "biased" && end.kind() == ";" => rest,
            all => all,
        };
        let mut read = Vec::new();
        while !rest.is_empty() {
            let arrow = rest.iter().position(|part| part.kind() == "=>")?;
            let (test, after) = (&rest[..arrow], &rest[arrow + 1..]);
            let length = match after.first()? {
                block if self.text(*block).starts_with('{') => 1,
                _ => {
                    let end = after.iter().position(|part| part.kind() == ",");
                    end.unwrap_or(after.len())
                }
            };
            let branch = self.branch(test, rest[arrow], after.get(..length)?)?;
            let code = format!("{}{}}}", branch.before, branch.text);
            let parsed = self.parser.parse(&code)?;
            if parsed.root_node().has_error() {
                return None;
            }
            let shift = branch.place.start as i64 - branch.before.len() as i64;
            read.push((parsed, shift, branch.place));
            let is_comma = after.get(length).is_some_and(|next| next.kind() == ",");
            rest = &after[length + usize::from(is_comma)..];
        }
        let mut branches = Vec::new();
        for (parsed, shift, place) in read {
            branches.extend(self.macro_part(parsed.root_node(), shift, place, false));
        }
        Some(branches)
    }

    /// `test` is what is before the `=>`.
    fn branch(&self, test: &[Node], arrow: Node, then: &[Node]) -> Option<Branch> {
        let place = |node: Node| {
            let span = self.span(node);
            span.start as usize..span.end as usize
        };
        let end = place(*then.last()?).end;
        let arrow = place(arrow);
        let is_channel = test.iter().any(|part| part.kind() == "->");
        let is_let = test.iter().any(|part| part.kind() == "=");
        let is_send = is_channel && self.text(*test.first()?) == "send";
        let (before, start) = match () {
            () if is_send => ("match Sender::", place(*test.first()?).start),
            () if is_channel => ("match ", place(*test.first()?).start),
            () if is_let => ("if let ", place(*test.first()?).start),
            // `else => a()`
            () => ("{", arrow.end),
        };
        let mut text = self.text.get(start..end)?.as_bytes().to_vec();
        // In broken code, a place can be shorter than what we know from its kind.
        let mut write = |place: Range<usize>, new: &[u8]| {
            let place = place.start.wrapping_sub(start)..place.end.wrapping_sub(start);
            let old = text.get_mut(place).filter(|old| old.len() == new.len());
            old.map(|old| old.copy_from_slice(new))
        };
        if is_channel {
            // `recv(a) -> x => ..` is `(a) { x => ..`.
            let [name, _, way, ..] = test else {
                return None;
            };
            // And `send(a, b) -> x => ..` is `Sender::send(a, b) { x => ..`.
            if !is_send {
                write(place(*name), &vec![b' '; place(*name).len()])?;
            }
            write(place(*way), b" {")?;
        } else if is_let {
            write(arrow, b" {")?;
            // `x = a(), if b => ..`
            let condition = test
                .windows(2)
                .rfind(|two| two[0].kind() == "," && two[1].kind() == "if");
            if let Some([comma, condition]) = condition {
                write(place(*comma), b" ")?;
                write(place(*condition), b"&&")?;
            }
        }
        Some(Branch {
            before,
            text: String::from_utf8(text).ok()?,
            place: start..end,
        })
    }
}
