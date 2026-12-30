//! Which rule of a `macro_rules` a call uses.

use crate::{Kind, NodeId, Span, Tree};

/// Whether a rule fits to a call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fits {
    Yes,
    No,
    /// It depends on more than we look at.
    Maybe,
}

/// A call of a macro.
pub struct Given<'t> {
    tree: &'t Tree,
    /// What is between its brackets.
    tokens: &'t [Span],
    /// Its arguments, as far as they could be read.
    args: &'t [NodeId],
}

impl<'t> Given<'t> {
    /// `None` if nobody can tell which rule it uses, as in another macro with `m!($x)`. There,
    /// `$x` can be anything.
    pub fn new(tree: &'t Tree, call: NodeId) -> Option<Self> {
        let Kind::Macro { args, .. } = tree.kind(call) else {
            return None;
        };
        let tokens = tree.tokens(tree.node(call).span);
        let open = tokens.iter().position(|&token| is_open(tree.text(token)))?;
        let close = tokens
            .iter()
            .rposition(|&token| is_close(tree.text(token)))?;
        let tokens = tokens.get(open + 1..close)?;
        let has_input = tokens
            .iter()
            .any(|&token| tree.text(token).starts_with('$'));
        (!has_input).then_some(Given { tree, tokens, args })
    }

    /// Whether a rule fits. `rule` is what it has between its first brackets, as in
    /// `$x:expr, $($rest:tt)*`.
    pub fn fits(&self, other: &Tree, rule: &[Span]) -> Fits {
        let mut rule = rule.iter().map(|&token| other.text(token));
        let mut left = self.tokens;
        while let Some(wanted) = rule.next() {
            let count = match wanted {
                // `$(,)?` is for a comma that somebody can leave out. Others can be there often.
                "$" if rule.by_ref().take(4).eq(["(", ",", ")", "?"]) => {
                    Ok(usize::from(self.first(left) == Some(",")))
                }
                "$" => Err(Fits::Maybe),
                // `$x:expr`
                _ if wanted.starts_with('$') => self.input(left, rule.nth(1).unwrap_or_default()),
                _ => match self.first(left) {
                    Some(word) if word == wanted => Ok(1),
                    // The same sign can be one token here, and two there.
                    Some(word) if is_sign(word) && is_sign(wanted) => Err(Fits::Maybe),
                    _ => Err(Fits::No),
                },
            };
            match count {
                Ok(count) => left = &left[count..],
                Err(fits) => return fits,
            }
        }
        match left.is_empty() {
            true => Fits::Yes,
            false => Fits::No,
        }
    }

    /// How many tokens an input of this kind takes, or why it takes none.
    fn input(&self, left: &[Span], kind: &str) -> Result<usize, Fits> {
        let first = self.first(left).ok_or(match kind {
            // It can be nothing at all.
            "vis" => Fits::Maybe,
            _ => Fits::No,
        })?;
        let is_word = first.chars().all(|c| c.is_alphanumeric() || c == '_');
        let is_number = first.starts_with(|c: char| c.is_ascii_digit());
        let is_text = first.ends_with(['"', '#', '\'']) && first.len() > 1;
        let is_plain = is_word || is_number || is_text;
        match kind {
            "expr" | "expr_2021" => self.value(left),
            "tt" | "block" if is_open(first) && (kind == "tt" || first == "{") => {
                Ok(self.group(left))
            }
            "tt" if is_plain || matches!(first, "," | ";") => Ok(1),
            "ident" if is_word && !is_number && first != "_" => Ok(1),
            "literal" if is_number || is_text || matches!(first, "true" | "false") => Ok(1),
            "ident" | "literal" | "block" if is_plain || is_open(first) => Err(Fits::No),
            _ => Err(Fits::Maybe),
        }
    }

    fn first(&self, left: &[Span]) -> Option<&'t str> {
        left.first().map(|&token| self.tree.text(token))
    }

    /// How many tokens an `$x:expr` takes. This goes by the arguments that we could read, because
    /// only a parser knows where `a::<b, c>(d)` ends.
    fn value(&self, left: &[Span]) -> Result<usize, Fits> {
        let span = |arg: &NodeId| self.tree.node(*arg).span;
        let start = left[0].start;
        let arg = self.args.partition_point(|arg| span(arg).start < start);
        let arg = self.args.get(arg).map(span);
        let arg = arg.filter(|arg| arg.start == start).ok_or(Fits::Maybe)?;
        let count = left.partition_point(|token| token.end <= arg.end);
        let text = |token: &Span| self.tree.text(*token);
        // In `a: 1` or `a => 1`, only the `a` is a value. And `struct A {}` is none.
        let is_other = |token: &Span| {
            matches!(
                text(token),
                ":" | "=>"
                    | "struct"
                    | "enum"
                    | "fn"
                    | "impl"
                    | "trait"
                    | "type"
                    | "use"
                    | "let"
                    | "mod"
                    | "static"
                    | "pub"
            )
        };
        let is_end = |next: &Span| matches!(text(next), "," | ";" | "=>");
        let is_whole = count > 0 && left.get(count).is_none_or(is_end);
        match is_whole && !left[..count].iter().any(is_other) {
            true => Ok(count),
            false => Err(Fits::Maybe),
        }
    }

    /// How many tokens there are up to the end of the brackets that start here.
    fn group(&self, left: &[Span]) -> usize {
        let mut depth = 0;
        let mut texts = left.iter().map(|&token| self.tree.text(token));
        let end = texts.position(|text| {
            depth += i32::from(is_open(text)) - i32::from(is_close(text));
            depth == 0
        });
        end.map_or(left.len(), |end| end + 1)
    }
}

pub fn is_open(token: &str) -> bool {
    matches!(token, "(" | "[" | "{")
}

pub fn is_close(token: &str) -> bool {
    matches!(token, ")" | "]" | "}")
}

/// Whether it is something like `=>` or `@`, and no word, text or bracket.
fn is_sign(token: &str) -> bool {
    let is_other = |c: char| c.is_alphanumeric() || "_\"'()[]{},;".contains(c);
    !token.contains(is_other)
}
