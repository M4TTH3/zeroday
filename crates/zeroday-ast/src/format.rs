//! Takes the text of a `format!` apart, or of another macro that puts values into a text.

use std::collections::HashMap;
use std::ops::Range;

use crate::{Kind, Literal, NodeId, Tree};

/// A part of the text in a `format!`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FormatPart<'a> {
    /// What is always there, as it was written. Only `{{` is already one `{`.
    Text(&'a str),
    /// A value, such as `{}` or `{name:?}`.
    Value {
        /// Which argument of the macro it is, counted from 0. `None` if there is no such one.
        arg: Option<usize>,
        /// What comes after the `:`, such as `?`.
        style: &'a str,
    },
}

impl Tree {
    /// The parts of a text in a macro. `text` is its number in `args`. Empty if that one is
    /// not a text.
    pub fn format_parts(&self, args: &[NodeId], text: usize) -> Vec<FormatPart<'_>> {
        let is_text = |id: &&NodeId| *self.kind(**id) == Kind::Literal(Literal::Text);
        let Some(format) = args.get(text).filter(is_text) else {
            return Vec::new();
        };
        let span = self.node(*format).span;
        let all = self.text(span);
        let (Some(start), Some(end)) = (all.find('"'), all.rfind('"')) else {
            return Vec::new();
        };
        // The `name` in `{name}` is an argument too, and comes after all others.
        let others = args[text + 1..].iter();
        let others = others.take_while(|&&arg| !span.contains(self.node(arg).span));
        let count = others.count();
        let by_number = |number: usize| (number < count).then(|| text + 1 + number);
        // A text can have thousands of names, so nobody goes through all of them for each.
        let (mut named, mut starts) = (HashMap::new(), HashMap::new());
        for (number, &arg) in args.iter().enumerate() {
            match self.kind(arg) {
                Kind::Named { name, .. } => named.entry(self.text(*name)).or_insert(number),
                _ => starts.entry(self.node(arg).span.start).or_insert(number),
            };
        }
        let by_name = |name: &str, at: usize| {
            let start = starts.get(&(span.start + at as u32));
            named.get(name).or(start).copied()
        };
        let mut parts = Vec::new();
        let mut next = 0;
        let mut from = start + 1;
        for hole in holes(all) {
            add_text(&all[from..hole.start - 1], &mut parts);
            from = hole.end + 1;
            let inside = &all[hole.clone()];
            let (name, style) = inside.split_once(':').unwrap_or((inside, ""));
            // `{:.*}` takes two, and the value is the second one.
            next += usize::from(style.contains(".*"));
            let arg = match (name.trim(), name.trim().parse()) {
                ("", _) => {
                    next += 1;
                    by_number(next - 1)
                }
                (_, Ok(number)) => by_number(number),
                (name, _) => by_name(name, hole.start),
            };
            parts.push(FormatPart::Value { arg, style });
        }
        add_text(all.get(from..end).unwrap_or_default(), &mut parts);
        parts
    }
}

/// What is in each `{..}` of the text in a `format!`, as places in that text. The quotes
/// around it have to be there.
pub fn holes(text: &str) -> Vec<Range<usize>> {
    let mut holes = Vec::new();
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
        if !text[..open].ends_with("\\u") || text.starts_with('r') {
            holes.push(open + 1..close);
        }
    }
    holes
}

/// Adds what is between two values.
fn add_text<'a>(mut text: &'a str, parts: &mut Vec<FormatPart<'a>>) {
    while let Some(at) = ["{{", "}}"].iter().filter_map(|two| text.find(two)).min() {
        parts.push(FormatPart::Text(&text[..=at]));
        text = &text[at + 2..];
    }
    if !text.is_empty() {
        parts.push(FormatPart::Text(text));
    }
}
