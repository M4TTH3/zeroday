//! What each `$name` of a macro stands for in one call of it.
//!
//! With `macro_rules! make { ($($name:ident: $ty:ty),*) => { .. } }`, the `$name` in
//! `make!(id: u64, age: u8)` is `id`, and then `age`. This goes through the words of the call once,
//! in the same way as the compiler. If it is not sure, it says nothing.

use std::collections::HashMap;

use crate::macro_words::is_input;
use crate::rule_for::{is_close, is_open};
use crate::{Kind, NodeId, Span, Tree};

/// More than that is only in code that a program wrote.
const MAX_WORDS: usize = 20_000;

/// One rule of a `macro_rules`.
pub struct Rule<'t> {
    /// Where the words start and end that a call has to have, without the brackets.
    wanted: Vec<&'t str>,
    /// For each bracket, the other one.
    partners: Vec<usize>,
    /// What the rule turns into.
    pub body: Span,
}

/// The place of an input among the turns of `$( .. )*`, from the outside in. Outside of these, it
/// is empty.
pub type Turn = Vec<u32>;

/// What the inputs of a rule are in one call.
#[derive(Debug, Default)]
pub struct Inputs<'t>(HashMap<&'t str, Vec<(Turn, Span)>>);

impl<'t> Inputs<'t> {
    /// Each value of an input such as `$name`.
    pub fn of(&self, name: &str) -> &[(Turn, Span)] {
        self.0.get(name).map_or(&[], Vec::as_slice)
    }

    /// Those that can be together with something from this turn.
    pub fn beside<'a>(&'a self, name: &str, turn: &'a [u32]) -> impl Iterator<Item = Span> + 'a {
        let values = self.of(name).iter();
        let values = values.filter(move |(other, _)| other.iter().zip(turn).all(|(a, b)| a == b));
        values.map(|&(_, span)| span)
    }

    /// Every input with its values.
    pub fn all(&self) -> impl Iterator<Item = (&'t str, &[(Turn, Span)])> {
        self.0
            .iter()
            .map(|(name, values)| (*name, values.as_slice()))
    }
}

/// A `$( .. ),*` that we are in.
struct Loop {
    start: usize,
    end: usize,
    /// The `,` between two of them.
    between: Option<usize>,
    /// The word after all of it.
    after: usize,
    is_once: bool,
    /// How much of the call was read before this turn. A turn can be empty, as for a `$v:vis`.
    from: usize,
}

/// Why a rule does not fit.
enum No {
    /// The next one may fit.
    Other,
    /// It depends on more than we look at.
    Unclear,
}

/// The rules of a `macro_rules`, from top to bottom.
pub fn rules(tree: &Tree, definition: NodeId) -> Vec<Rule<'_>> {
    let tokens = tree.tokens(tree.node(definition).span);
    if tokens.len() > MAX_WORDS {
        return Vec::new();
    }
    let tokens = with_signs_between(tree, tokens);
    let words: Vec<&str> = tokens.iter().map(|&token| tree.text(token)).collect();
    let partners = partners(&words);
    let mut found = Vec::new();
    // `macro_rules! name {`
    let is_start = |word: &&str| matches!(*word, "macro_rules!" | "macro_rules" | "!");
    let mut at = words.iter().take_while(|word| is_start(word)).count() + 2;
    while let Some(&open) = words.get(at).filter(|word| is_open(word)) {
        let end = partners[at];
        let body = end + 2;
        let is_whole = words.get(end + 1) == Some(&"=>") && end > at && !open.is_empty();
        if !is_whole || words.get(body).is_none_or(|word| !is_open(word)) {
            break;
        }
        let shift = at + 1;
        found.push(Rule {
            wanted: words[shift..end].to_vec(),
            partners: partners[shift..end]
                .iter()
                .map(|&partner| partner.saturating_sub(shift))
                .collect(),
            body: Span {
                start: tokens[body].start,
                end: tokens[partners[body]].end,
            },
        });
        at = partners[body] + 1;
        at += usize::from(words.get(at) == Some(&";"));
    }
    found
}

/// The parser gives no token for the `,` in `$( .. ),*`, so this adds them.
fn with_signs_between(tree: &Tree, tokens: &[Span]) -> Vec<Span> {
    let mut all = Vec::with_capacity(tokens.len());
    for (at, &token) in tokens.iter().enumerate() {
        all.push(token);
        let next = tokens.get(at + 1).copied().unwrap_or(token);
        if tree.text(token) == ")" && matches!(tree.text(next), "*" | "+" | "?") {
            let gap = Span {
                start: token.end,
                end: next.start,
            };
            let text = tree.text(gap);
            let start = gap.start + (text.len() - text.trim_start().len()) as u32;
            let end = start + text.trim().len() as u32;
            all.extend((start < end).then_some(Span { start, end }));
        }
    }
    all
}

fn partners(words: &[&str]) -> Vec<usize> {
    let mut partners: Vec<usize> = (0..words.len()).collect();
    let mut opened = Vec::new();
    for (at, word) in words.iter().enumerate() {
        if is_open(word) {
            opened.push(at);
        } else if is_close(word)
            && let Some(open) = opened.pop()
        {
            partners[at] = open;
            partners[open] = at;
        }
    }
    partners
}

/// Which rule a call uses, and what the inputs are there. `None` if nobody can tell, as for a
/// call in another macro that passes on its own `$x`.
pub fn inputs_of<'t>(tree: &Tree, call: NodeId, rules: &[Rule<'t>]) -> Option<(usize, Inputs<'t>)> {
    if !matches!(tree.kind(call), Kind::Macro { .. }) {
        return None;
    }
    let tokens = tree.tokens(tree.node(call).span);
    let is_word = |is_it: fn(&str) -> bool| move |token: &Span| is_it(tree.text(*token));
    let open = tokens.iter().position(is_word(is_open))?;
    let close = tokens.iter().rposition(is_word(is_close))?;
    let tokens = tokens.get(open + 1..close)?;
    let words: Vec<&str> = tokens.iter().map(|&token| tree.text(token)).collect();
    if words.len() > MAX_WORDS || words.iter().any(|word| word.starts_with('$')) {
        return None;
    }
    let given = Given {
        partners: partners(&words),
        words,
        tokens,
    };
    for (number, rule) in rules.iter().enumerate() {
        match given.fit(rule) {
            Ok(inputs) => return Some((number, inputs)),
            Err(No::Other) => {}
            Err(No::Unclear) => return None,
        }
    }
    None
}

/// What is between the brackets of a call.
struct Given<'c> {
    words: Vec<&'c str>,
    partners: Vec<usize>,
    tokens: &'c [Span],
}

impl Given<'_> {
    fn fit<'t>(&self, rule: &Rule<'t>) -> Result<Inputs<'t>, No> {
        let wanted = &rule.wanted;
        let mut inputs = Inputs::default();
        let mut loops: Vec<Loop> = Vec::new();
        let mut turn: Turn = Vec::new();
        let (mut at, mut left) = (0, 0);
        loop {
            // One turn of a `$( .. ),*` is over.
            if let Some(around) = loops.last_mut()
                && at == around.end
            {
                let next = match around.between {
                    Some(sign) if self.words.get(left) == Some(&wanted[sign]) => Some(left + 1),
                    Some(_) => None,
                    None => Some(left),
                };
                let next = next.filter(|_| !around.is_once && left > around.from);
                let next = next.filter(|&next| self.can_start(rule, around.start, next));
                match next {
                    Some(next) if next < self.words.len() => {
                        around.from = left;
                        (at, left) = (around.start, next);
                        if let Some(count) = turn.last_mut() {
                            *count += 1;
                        }
                    }
                    _ => {
                        at = around.after;
                        loops.pop();
                        turn.pop();
                    }
                }
                continue;
            }
            let Some(&word) = wanted.get(at) else {
                break;
            };
            if word == "$" {
                let new = loop_at(rule, at).ok_or(No::Unclear)?;
                let new = Loop { from: left, ..new };
                let can_start = self.can_start(rule, new.start, left);
                let is_unclear = can_start
                    && !is_plain(wanted, new.start)
                    && wanted
                        .get(new.after)
                        .is_some_and(|next| !is_close(next) && self.words.get(left) == Some(next));
                if is_unclear {
                    return Err(No::Unclear);
                }
                if can_start && left < self.words.len() {
                    at = new.start;
                    loops.push(new);
                    turn.push(0);
                } else {
                    at = new.after;
                }
                continue;
            }
            if is_input(word) && wanted.get(at + 1) == Some(&":") {
                let kind = wanted.get(at + 2).copied().unwrap_or_default();
                let count = self.count(left, kind)?;
                let tokens = self.tokens.get(left..left + count).unwrap_or_default();
                if let (Some(first), Some(last)) = (tokens.first(), tokens.last()) {
                    let (start, end) = (first.start, last.end);
                    let value = (turn.clone(), Span { start, end });
                    inputs.0.entry(word).or_default().push(value);
                }
                (at, left) = (at + 3, left + count);
                continue;
            }
            match self.words.get(left) {
                Some(&given) if given == word => (at, left) = (at + 1, left + 1),
                Some(given) if is_sign(given) && is_sign(word) => return Err(No::Unclear),
                _ => return Err(No::Other),
            }
        }
        match left == self.words.len() {
            true => Ok(inputs),
            false => Err(No::Other),
        }
    }

    /// Whether the code can go on with what a rule wants at this place.
    fn can_start(&self, rule: &Rule, mut at: usize, left: usize) -> bool {
        let wanted = &rule.wanted;
        // `$( $(#[$attr])* $name )*`
        while wanted.get(at) == Some(&"$") {
            let Some(inner) = loop_at(rule, at) else {
                return false;
            };
            if self.words.get(left) == wanted.get(inner.start) {
                return true;
            }
            at = inner.after;
        }
        match (wanted.get(at), self.words.get(left)) {
            (Some(word), Some(given)) if is_input(word) => {
                let kind = wanted.get(at + 2).copied().unwrap_or_default();
                !is_close(given) && (kind == "vis" || self.count(left, kind).is_ok_and(|n| n > 0))
            }
            (Some(word), Some(given)) => word == given,
            _ => false,
        }
    }

    /// How many words an input of this kind takes.
    fn count(&self, left: usize, kind: &str) -> Result<usize, No> {
        let Some(&first) = self.words.get(left) else {
            return match kind {
                "vis" => Ok(0),
                _ => Err(No::Other),
            };
        };
        let is_name = first.starts_with(|c: char| c.is_alphabetic() || c == '_') && !is_text(first);
        let is_number = first.starts_with(|c: char| c.is_ascii_digit());
        let one_if = |is_it| if is_it { Ok(1) } else { Err(No::Other) };
        match kind {
            _ if is_close(first) => match kind {
                "vis" => Ok(0),
                _ => Err(No::Other),
            },
            "tt" => Ok(self.end_of_one(left) - left),
            "ident" => one_if(is_name && first != "_"),
            "lifetime" if first == "'" => Ok(2),
            "lifetime" => Err(No::Other),
            "literal" if first == "-" && self.words.len() > left + 1 => Ok(2),
            "literal" => one_if(is_number || is_text(first) || matches!(first, "true" | "false")),
            "block" if first == "{" => Ok(self.end_of_one(left) - left),
            "block" => Err(No::Other),
            "vis" => Ok(match self.words.get(left + 1) {
                _ if first != "pub" => 0,
                Some(&"(") => self.partners[left + 1] + 1 - left,
                _ => 1,
            }),
            "ty" | "path" => self.up_to(left, |word| {
                matches!(
                    word,
                    "," | ";" | "=>" | "=" | "|" | "{" | ":" | "as" | "where"
                )
            }),
            "meta" => self.up_to(left, |word| word == ","),
            // Only a parser knows where a value with a `|a, b| a + b` in it ends.
            "expr" | "expr_2021" => {
                let count = self.up_to(left, |word| matches!(word, "," | ";" | "=>"))?;
                match self.words[left..left + count].contains(&"|") {
                    true => Err(No::Unclear),
                    false => Ok(count),
                }
            }
            _ => Err(No::Unclear),
        }
    }

    /// How many words there are before one that ends the input. What is in brackets does not count,
    /// also not in `<..>`.
    fn up_to(&self, left: usize, is_end: impl Fn(&str) -> bool) -> Result<usize, No> {
        let mut depth = 0;
        let mut at = left;
        while let Some(&word) = self.words.get(at) {
            if is_close(word) || depth == 0 && (is_end(word) || word == ">") {
                break;
            }
            // `a < b` is no bracket, but `Vec<u8>` and `a::<u8>()` have some.
            let is_type = at > left
                && (self.words[at - 1] == "::"
                    || self.words[at - 1].starts_with(char::is_uppercase)
                    || is_end(":"));
            match word {
                "<" if is_type || at == left => depth += 1,
                ">" => depth -= 1,
                ">>" if depth > 1 => depth -= 2,
                _ => {}
            }
            at = self.end_of_one(at);
        }
        match (at - left, depth) {
            (0, _) => Err(No::Other),
            (count, 0) => Ok(count),
            _ => Err(No::Unclear),
        }
    }

    /// The end of a word, or of everything in a bracket.
    fn end_of_one(&self, at: usize) -> usize {
        match is_open(self.words[at]) {
            true => self.partners[at].max(at) + 1,
            false => at + 1,
        }
    }
}

/// The `$( .. ),*` that starts at a `$`.
fn loop_at(rule: &Rule, at: usize) -> Option<Loop> {
    let wanted = &rule.wanted;
    if wanted.get(at + 1) != Some(&"(") {
        return None;
    }
    let end = rule.partners[at + 1];
    let is_count = |at: usize| {
        let word = wanted.get(at)?;
        matches!(*word, "*" | "+" | "?").then_some(*word)
    };
    let (between, count) = match is_count(end + 1) {
        // A `+` can also be between two of them.
        Some(_) if is_count(end + 2).is_some() && wanted[end + 1] != "?" => {
            (Some(end + 1), end + 2)
        }
        Some(_) => (None, end + 1),
        None => (Some(end + 1), end + 2),
    };
    let sign = is_count(count)?;
    (end > at + 1).then_some(Loop {
        start: at + 2,
        end,
        between,
        after: count + 1,
        is_once: sign == "?",
        from: 0,
    })
}

/// Whether a rule wants one certain word here.
fn is_plain(wanted: &[&str], at: usize) -> bool {
    wanted.get(at).is_some_and(|word| !word.starts_with('$'))
}

fn is_text(word: &str) -> bool {
    word.len() > 1 && word.ends_with(['"', '#', '\''])
}

/// Whether it is something like `=>` or `@`, and no word, text or bracket.
fn is_sign(token: &str) -> bool {
    let is_other = |c: char| c.is_alphanumeric() || "_\"'()[]{},;".contains(c);
    !token.contains(is_other)
}
