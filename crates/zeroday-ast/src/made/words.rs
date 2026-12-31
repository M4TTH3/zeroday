//! The words of a macro and of its calls, and what a macro gives to another one.

use std::collections::BTreeSet;
use std::ops::Range;

use super::inputs::{Inputs, Turn};
use crate::macro_words::is_input;
use crate::rule_for::{is_close, is_open};
use crate::{Place, Span, Tree};

/// More than that is only in code that a program wrote.
const MAX_WORDS: usize = 20_000;

/// A word, and where somebody wrote it.
#[derive(Clone, Copy, Debug)]
pub struct Word<'t> {
    pub text: &'t str,
    pub span: Span,
    /// The call or the `macro_rules` that it is in.
    pub from: Place,
}

/// Some words after each other, such as what is in the brackets of a call.
#[derive(Clone, Debug, Default)]
pub struct Words<'t> {
    pub all: Vec<Word<'t>>,
    /// For each bracket, the other one.
    pub partners: Vec<usize>,
}

/// The rules of a `macro_rules`, from top to bottom.
#[derive(Debug, Default)]
pub struct Rules<'t> {
    /// What the macro is called.
    pub name: &'t str,
    pub words: Words<'t>,
    pub all: Vec<Rule>,
}

/// One rule of a `macro_rules`.
#[derive(Debug)]
pub struct Rule {
    /// The words that a call has to have, without the brackets.
    pub wanted: Range<usize>,
    /// The words that it turns into.
    makes: Range<usize>,
    /// The same as a part of the code, with the brackets.
    pub body: Span,
}

/// A call of another macro in the code of a rule.
#[derive(Debug)]
pub struct CallInRule {
    pub rule: usize,
    /// The words in its brackets.
    inside: Range<usize>,
    /// Each `$( .. )*` around it, from the outside in.
    around: Vec<Repeated>,
}

/// A `$( .. ),*`, by the number of its words.
#[derive(Clone, Copy, Debug)]
pub struct Repeated {
    pub start: usize,
    pub end: usize,
    /// The `,` between two of them.
    pub between: Option<usize>,
    /// The word after all of it.
    pub after: usize,
    pub is_once: bool,
}

impl<'t> Words<'t> {
    fn new(all: Vec<Word<'t>>) -> Self {
        let partners = partners(&all);
        Words { all, partners }
    }

    /// What is in the brackets of a call. `None` if it has none, or far too much.
    pub fn in_call(tree: &'t Tree, call: Place) -> Option<Self> {
        let tokens = tree.tokens(tree.node(call.node).span);
        let is_word = |is_it: fn(&str) -> bool| move |token: &Span| is_it(tree.text(*token));
        let open = tokens.iter().position(is_word(is_open))?;
        let close = tokens.iter().rposition(is_word(is_close))?;
        let inside = tokens.get(open + 1..close)?;
        if inside.len() > MAX_WORDS {
            return None;
        }
        let brackets = Span {
            start: tokens[open].end,
            end: tokens[close].start,
        };
        Some(Words::new(with_docs(tree, call, brackets, inside)))
    }

    pub fn text(&self, at: usize) -> Option<&'t str> {
        self.all.get(at).map(|word| word.text)
    }

    /// The end of a word, or of everything in a bracket.
    pub fn end_of_one(&self, at: usize) -> usize {
        match is_open(self.all[at].text) {
            true => self.partners[at].max(at) + 1,
            false => at + 1,
        }
    }

    /// The `$( .. ),*` that starts at a `$`.
    pub fn repeated_at(&self, at: usize) -> Option<Repeated> {
        if self.text(at + 1) != Some("(") {
            return None;
        }
        let end = self.partners[at + 1];
        let is_count = |at: usize| matches!(self.text(at), Some("*" | "+" | "?"));
        let (between, count) = match is_count(end + 1) {
            // A `+` can also be between two of them.
            true if is_count(end + 2) && self.text(end + 1) != Some("?") => {
                (Some(end + 1), end + 2)
            }
            true => (None, end + 1),
            false => (Some(end + 1), end + 2),
        };
        (end > at + 1 && is_count(count)).then_some(Repeated {
            start: at + 2,
            end,
            between,
            after: count + 1,
            is_once: self.text(count) == Some("?"),
        })
    }
}

impl<'t> Rules<'t> {
    pub fn of(tree: &'t Tree, definition: Place) -> Self {
        let tokens = tree.tokens(tree.node(definition.node).span);
        if tokens.len() > MAX_WORDS {
            return Rules::default();
        }
        let words = Words::new(with_signs_between(tree, definition, tokens));
        let mut all = Vec::new();
        // `macro_rules! name {`
        let is_start = |word: &&Word| matches!(word.text, "macro_rules!" | "macro_rules" | "!");
        let name = words.all.iter().take_while(is_start).count();
        let mut at = name + 2;
        while words.text(at).is_some_and(is_open) {
            let end = words.partners[at];
            let body = end + 2;
            let is_whole = words.text(end + 1) == Some("=>") && end > at;
            if !is_whole || !words.text(body).is_some_and(is_open) {
                break;
            }
            let last = words.partners[body];
            all.push(Rule {
                wanted: at + 1..end,
                makes: body + 1..last.max(body + 1),
                body: Span {
                    start: words.all[body].span.start,
                    end: words.all[last].span.end,
                },
            });
            at = last + 1;
            at += usize::from(words.text(at) == Some(";"));
        }
        let name = words.text(name).unwrap_or_default();
        Rules { name, words, all }
    }

    /// The inputs of a rule that are only used in one of these places. That is for a `$rest:tt`,
    /// as nobody asks for the type or name of one.
    pub fn only_in(&self, rule: usize, places: &[Span]) -> BTreeSet<&'t str> {
        let Rule { wanted, makes, .. } = &self.all[rule];
        let words = self.words.all[wanted.clone()].windows(3);
        let inputs = words.filter(|words| words[1].text == ":" && words[2].text == "tt");
        let mut found: BTreeSet<&str> = inputs.map(|words| words[0].text).collect();
        for word in &self.words.all[makes.clone()] {
            if !places.iter().any(|place| place.contains(word.span)) {
                found.remove(word.text);
            }
        }
        found
    }

    /// Where a call of another macro is, as `other!($name)`. `None` if it is in no rule.
    pub fn call_at(&self, span: Span) -> Option<CallInRule> {
        let all = &self.words.all;
        let first = all.partition_point(|word| word.span.start < span.start);
        let is_bracket = |&at: &usize| is_open(all[at].text);
        let open = (first..all.len()).find(is_bracket)?;
        let inside = open + 1..self.words.partners[open].max(open + 1);
        let rule = self
            .all
            .iter()
            .position(|rule| rule.makes.contains(&open))?;
        let is_whole = all.get(inside.end)?.span.end <= span.end;
        is_whole.then(|| CallInRule {
            rule,
            inside,
            around: self.around(rule, open),
        })
    }

    /// What such a call gives to the other macro, and in which turn. In a `$( .. )*` there is one
    /// for each turn. `None` if nobody can tell, or if that would be more than `left` words.
    pub fn given_to(
        &self,
        call: &CallInRule,
        inputs: &Inputs<'t>,
        left: &mut usize,
    ) -> Option<Vec<(Turn, Words<'t>)>> {
        /// Reading a call takes some time, also if there is nothing in it.
        const COST: usize = 10;

        let mut turns = vec![Turn::new()];
        for group in &call.around {
            let mut inner = Vec::new();
            for turn in turns {
                let count = self.turns(group, inputs, &turn, left)?;
                *left = left.checked_sub(count)?;
                inner.extend((0..count as u32).map(|number| [&turn[..], &[number]].concat()));
            }
            turns = inner;
        }
        let mut found = Vec::new();
        for turn in turns {
            *left = left.checked_sub(COST)?;
            let words = self.write(call.inside.clone(), inputs, turn.clone(), left)?;
            found.push((turn, words));
        }
        Some(found)
    }

    /// Each `$( .. )*` around a word, from the outside in.
    fn around(&self, rule: usize, word: usize) -> Vec<Repeated> {
        let mut at = self.all[rule].makes.start;
        let mut found = Vec::new();
        while at < word {
            let group = match self.words.text(at) {
                Some("$") => self.words.repeated_at(at),
                _ => None,
            };
            at = match group {
                Some(group) if word < group.end => {
                    found.push(group);
                    group.start
                }
                Some(group) => group.after,
                None => at + 1,
            };
        }
        found
    }

    /// How often a `$( .. )*` is repeated. Every input in it says the same.
    fn turns(
        &self,
        group: &Repeated,
        inputs: &Inputs,
        turn: &[u32],
        left: &mut usize,
    ) -> Option<usize> {
        let inside = &self.words.all[group.start..group.end];
        *left = left.checked_sub(inside.len())?;
        let names = inside.iter().filter(|word| is_input(word.text));
        let counts = names.map(|word| {
            let last = inputs.beside_or_empty(word.text, turn).last();
            let number = last.and_then(|(deeper, _)| deeper.get(turn.len()));
            number.map_or(0, |&number| number as usize + 1)
        });
        Some(counts.max().unwrap_or(0))
    }

    /// Some words of a rule with what each `$x` in them is.
    fn write(
        &self,
        words: Range<usize>,
        inputs: &Inputs<'t>,
        mut turn: Turn,
        left: &mut usize,
    ) -> Option<Words<'t>> {
        let mut found = Vec::new();
        let mut loops: Vec<(Repeated, usize)> = Vec::new();
        let mut at = words.start;
        loop {
            // One turn of a `$( .. ),*` is over.
            if let Some(&(group, count)) = loops.last()
                && at == group.end
            {
                let number = turn.last_mut()?;
                *number += 1;
                if (*number as usize) < count {
                    found.extend(group.between.map(|sign| self.words.all[sign]));
                    at = group.start;
                } else {
                    turn.pop();
                    loops.pop();
                    at = group.after;
                }
                continue;
            }
            if at >= words.end {
                break;
            }
            let word = self.words.all[at];
            *left = left.checked_sub(1)?;
            if word.text == "$" {
                let group = self.words.repeated_at(at)?;
                match self.turns(&group, inputs, &turn, left)? {
                    0 => at = group.after,
                    count => {
                        loops.push((group, count));
                        turn.push(0);
                        at = group.start;
                    }
                }
                continue;
            }
            at += 1;
            if !inputs.has(word.text) {
                found.push(word);
                continue;
            }
            match inputs.beside_or_empty(word.text, &turn) {
                [] => {}
                [(own, value)] if own.len() <= turn.len() => {
                    *left = left.checked_sub(value.len())?;
                    found.extend_from_slice(&inputs.given.all[value.clone()]);
                }
                _ => return None,
            }
        }
        Some(Words::new(found))
    }
}

/// The words of a call, and `# [ doc = ".." ]` for each `/// ..` between them.
fn with_docs<'t>(tree: &'t Tree, call: Place, all: Span, tokens: &[Span]) -> Vec<Word<'t>> {
    let word = |text, span| Word {
        text,
        span,
        from: call,
    };
    let comments = tree.comments();
    let first = comments.partition_point(|comment| comment.start < all.start);
    let comments = comments[first..].iter();
    let is_doc = |span: &&Span| {
        let text = tree.text(**span);
        let is_block = text.starts_with("/**") && !text.starts_with("/***") && text != "/**/";
        text.starts_with("///") && !text.starts_with("////") || is_block
    };
    let comments = comments.take_while(|comment| comment.end <= all.end);
    let mut docs = comments.filter(is_doc).peekable();
    let mut words = Vec::with_capacity(tokens.len());
    let mut add_doc = |words: &mut Vec<Word<'t>>, before: u32| {
        while let Some(&doc) = docs.next_if(|doc| doc.start < before) {
            let parts = ["#", "[", "doc", "=", tree.text(doc), "]"];
            words.extend(parts.map(|part| word(part, doc)));
        }
    };
    for &token in tokens {
        add_doc(&mut words, token.start);
        words.push(word(tree.text(token), token));
    }
    add_doc(&mut words, all.end);
    words
}

/// The parser gives no token for the `,` in `$( .. ),*`, so this adds them.
fn with_signs_between<'t>(tree: &'t Tree, from: Place, tokens: &[Span]) -> Vec<Word<'t>> {
    let word = |span| Word {
        text: tree.text(span),
        span,
        from,
    };
    let mut all = Vec::with_capacity(tokens.len());
    for (at, &token) in tokens.iter().enumerate() {
        all.push(word(token));
        let next = tokens.get(at + 1).copied().unwrap_or(token);
        if tree.text(token) == ")" && matches!(tree.text(next), "*" | "+" | "?") {
            let gap = Span {
                start: token.end,
                end: next.start,
            };
            let text = tree.text(gap);
            let start = gap.start + (text.len() - text.trim_start().len()) as u32;
            let end = start + text.trim().len() as u32;
            all.extend((start < end).then(|| word(Span { start, end })));
        }
    }
    all
}

fn partners(words: &[Word]) -> Vec<usize> {
    let mut partners: Vec<usize> = (0..words.len()).collect();
    let mut opened = Vec::new();
    for (at, word) in words.iter().enumerate() {
        if is_open(word.text) {
            opened.push(at);
        } else if is_close(word.text)
            && let Some(open) = opened.pop()
        {
            partners[at] = open;
            partners[open] = at;
        }
    }
    partners
}
