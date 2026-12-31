//! What each `$name` of a macro stands for in one call of it.
//!
//! With `macro_rules! make { ($($name:ident: $ty:ty),*) => { .. } }`, the `$name` in
//! `make!(id: u64, age: u8)` is `id`, and then `age`. This goes through the words of the call once,
//! in the same way as the compiler. If it is not sure, it says nothing.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ops::Range;

use super::words::{Repeated, Rule, Rules, Word, Words};
use crate::macro_words::is_input;
use crate::rule_for::is_close;

/// No type and no value starts with one of these.
const NO_START: &[&str] = &[
    "as", "else", "enum", "in", "mod", "mut", "pub", "ref", "struct", "trait", "type", "use",
    "where",
];

/// What a value can start with, apart from words and brackets.
const STARTS_VALUE: &[&str] = &[
    "!", "#", "&", "&&", "'", "*", "-", "..", "..=", "::", "<", "<<", "|", "||",
];

/// The same for a type.
const STARTS_TYPE: &[&str] = &["!", "&", "&&", "'", "*", "::", "<", "<<", "?"];

/// Another word can come after these, or before them, in one value or type.
const JOINS: &[&str] = &[
    "as", "async", "await", "break", "const", "dyn", "else", "extern", "fn", "for", "if", "impl",
    "in", "let", "loop", "match", "move", "mut", "raw", "ref", "return", "static", "unsafe",
    "while", "yield",
];

/// The place of an input among the turns of `$( .. )*`, from the outside in. Outside of these, it
/// is empty.
pub type Turn = Vec<u32>;

/// One value of an input, by the number of its words.
type Value = (Turn, Range<usize>);

/// What the inputs of a rule are in one call.
#[derive(Debug, Default)]
pub struct Inputs<'t> {
    /// The words of the call.
    pub given: Words<'t>,
    /// The values of each input, in the order of their turns.
    values: BTreeMap<&'t str, Vec<Value>>,
}

impl<'t> Inputs<'t> {
    /// Whether a rule has an input such as `$name`.
    pub fn has(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    /// Each value of an input such as `$name`.
    pub fn of(&self, name: &str) -> impl Iterator<Item = (&Turn, &[Word<'t>])> {
        self.beside(name, &[])
    }

    /// Those that can be together with something from this turn.
    pub fn beside(&self, name: &str, turn: &[u32]) -> impl Iterator<Item = (&Turn, &[Word<'t>])> {
        let values = self.beside_or_empty(name, turn).iter();
        let values = values.map(|(turn, words)| (turn, &self.given.all[words.clone()]));
        values.filter(|(_, words)| !words.is_empty())
    }

    /// The same, also for a `$v:vis` that has no words.
    pub(super) fn beside_or_empty(&self, name: &str, turn: &[u32]) -> &[Value] {
        let values = self.values.get(name).map_or(&[][..], Vec::as_slice);
        // All of them have the same length, and only the part that both have counts.
        let order = |(own, _): &Value| {
            let mut both = own.iter().zip(turn).map(|(own, other)| own.cmp(other));
            both.find(|order| order.is_ne()).unwrap_or(Ordering::Equal)
        };
        let first = values.partition_point(|value| order(value).is_lt());
        let count = values[first..].partition_point(|value| order(value).is_eq());
        &values[first..first + count]
    }

    /// The name of every input.
    pub fn names(&self) -> impl Iterator<Item = &'t str> {
        self.values.keys().copied()
    }
}

/// A `$( .. ),*` that we are in.
struct Loop {
    group: Repeated,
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

impl<'t> Rules<'t> {
    /// Which rule a call with these words uses, and what the inputs are there. `None` if nobody can
    /// tell, as for a call in another macro that passes on its own `$x`.
    pub fn inputs(&self, given: Words<'t>) -> Option<(usize, Inputs<'t>)> {
        if given.all.iter().any(|word| is_input(word.text)) {
            return None;
        }
        for (number, rule) in self.all.iter().enumerate() {
            let call = Given {
                rules: &self.words,
                given: &given,
            };
            match call.fit(rule) {
                Ok(values) => return Some((number, Inputs { given, values })),
                Err(No::Other) => {}
                Err(No::Unclear) => return None,
            }
        }
        None
    }
}

/// A call of a macro, next to the rules of it.
struct Given<'c, 't> {
    rules: &'c Words<'t>,
    given: &'c Words<'t>,
}

impl<'t> Given<'_, 't> {
    fn fit(&self, rule: &Rule) -> Result<BTreeMap<&'t str, Vec<Value>>, No> {
        let mut values: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        let mut loops: Vec<Loop> = Vec::new();
        let mut turn: Turn = Vec::new();
        let count_of_all = self.given.all.len();
        let (mut at, mut left) = (rule.wanted.start, 0);
        loop {
            // One turn of a `$( .. ),*` is over.
            if let Some(Loop { group, from }) = loops.last_mut()
                && at == group.end
            {
                let next = match group.between {
                    Some(sign) if self.word(left) == self.rules.text(sign) => Some(left + 1),
                    Some(_) => None,
                    None => Some(left),
                };
                let next = next.filter(|_| !group.is_once && left > *from);
                let next = next.filter(|&next| self.can_start(group.start, group.end, next));
                match next {
                    Some(next) if next < count_of_all => {
                        *from = left;
                        (at, left) = (group.start, next);
                        if let Some(count) = turn.last_mut() {
                            *count += 1;
                        }
                    }
                    _ => {
                        at = group.after;
                        loops.pop();
                        turn.pop();
                    }
                }
                continue;
            }
            if at >= rule.wanted.end {
                break;
            }
            let word = self.rules.all[at].text;
            if word == "$" {
                let group = self.rules.repeated_at(at).ok_or(No::Unclear)?;
                let can_start = self.can_start(group.start, group.end, left);
                let is_plain = |word: &str| !word.starts_with('$');
                let next = self.rules.text(group.after);
                let next = next.filter(|next| group.after < rule.wanted.end && !is_close(next));
                let is_unclear = can_start
                    && !self.rules.text(group.start).is_some_and(is_plain)
                    && next.is_some_and(|next| self.word(left) == Some(next));
                if is_unclear {
                    return Err(No::Unclear);
                }
                if can_start && left < count_of_all {
                    at = group.start;
                    loops.push(Loop { group, from: left });
                    turn.push(0);
                } else {
                    at = group.after;
                }
                continue;
            }
            if is_input(word) && self.rules.text(at + 1) == Some(":") {
                let kind = self.rules.text(at + 2).unwrap_or_default();
                let count = self.count(left, kind)?;
                let words = (turn.clone(), left..left + count);
                values.entry(word).or_default().push(words);
                (at, left) = (at + 3, left + count);
                continue;
            }
            match self.word(left) {
                Some(given) if given == word => (at, left) = (at + 1, left + 1),
                Some(given) if is_sign(given) && is_sign(word) => return Err(No::Unclear),
                _ => return Err(No::Other),
            }
        }
        match left == count_of_all {
            true => Ok(values),
            false => Err(No::Other),
        }
    }

    /// A word of the call.
    fn word(&self, at: usize) -> Option<&'t str> {
        self.given.text(at)
    }

    /// Whether the code can go on with what a `$( .. )*` wants from `at` to `end`.
    fn can_start(&self, mut at: usize, end: usize, left: usize) -> bool {
        // `$( $(#[$attr])* $name )*`
        while at < end && self.rules.text(at) == Some("$") {
            let Some(inner) = self.rules.repeated_at(at) else {
                return false;
            };
            if self.word(left) == self.rules.text(inner.start) {
                return true;
            }
            at = inner.after;
        }
        match (self.rules.text(at), self.word(left)) {
            _ if at >= end => false,
            (Some(word), Some(given)) if is_input(word) => {
                let kind = self.rules.text(at + 2).unwrap_or_default();
                !is_close(given) && (kind == "vis" || self.count(left, kind).is_ok_and(|n| n > 0))
            }
            (Some(word), Some(given)) => word == given,
            _ => false,
        }
    }

    /// How many words an input of this kind takes.
    fn count(&self, left: usize, kind: &str) -> Result<usize, No> {
        let Some(first) = self.word(left).filter(|first| !is_close(first)) else {
            return match kind {
                "vis" => Ok(0),
                _ => Err(No::Other),
            };
        };
        let one_if = |is_it| if is_it { Ok(1) } else { Err(No::Other) };
        let is_literal = is_number(first) || is_text(first) || matches!(first, "true" | "false");
        let after = self.given.end_of_one(left);
        match kind {
            "tt" => Ok(after - left),
            "ident" => one_if(is_name(first) && first != "_"),
            "lifetime" if first == "'" => Ok(2),
            "lifetime" => Err(No::Other),
            "literal" if first == "-" && self.word(left + 1).is_some() => Ok(2),
            "literal" => one_if(is_literal),
            "block" if first == "{" => Ok(after - left),
            "block" => Err(No::Other),
            "vis" => Ok(self.visibility(left)),
            "ty" | "path" if !can_start_with(first, STARTS_TYPE) => Err(No::Other),
            "ty" | "path" => self.up_to(left, |word| {
                matches!(
                    word,
                    "," | ";" | "=>" | "=" | "|" | "{" | ":" | "@" | "as" | "where"
                )
            }),
            "meta" => self.up_to(left, |word| word == ","),
            "expr" | "expr_2021"
                if matches!(first, "fn" | "impl") || !can_start_with(first, STARTS_VALUE) =>
            {
                Err(No::Other)
            }
            "expr" | "expr_2021" | "stmt" => self.value(left),
            "item" => self.item(left),
            "pat" | "pat_param" => {
                let is_end = |word: &str| matches!(word, "," | "=>" | "=" | "if" | "in");
                let count = self.up_to(left, is_end)?;
                let words = &self.given.all[left..left + count];
                // How much of `A | B` it takes depends on the edition.
                match words.iter().any(|word| word.text == "|") {
                    true => Err(No::Unclear),
                    false => Ok(count),
                }
            }
            _ => Err(No::Unclear),
        }
    }

    /// How many words of a `pub(crate)` there are.
    fn visibility(&self, left: usize) -> usize {
        match (self.word(left), self.word(left + 1)) {
            (Some("pub"), Some("(")) => self.given.end_of_one(left + 1) - left,
            (Some("pub"), _) => 1,
            _ => 0,
        }
    }

    /// How many words there are before one that ends the input. What is in brackets does not count,
    /// also not in `<..>`.
    fn up_to(&self, left: usize, is_end: impl Fn(&str) -> bool) -> Result<usize, No> {
        let mut depth = 0;
        let mut at = left;
        while let Some(word) = self.word(at) {
            let is_over = || is_end(word) || word == ">" || self.starts_another(left, at, true);
            if is_close(word) || depth == 0 && is_over() {
                break;
            }
            depth += self.change_of_depth(at, left, is_end(":"));
            at = self.given.end_of_one(at);
        }
        count_of(at - left, depth)
    }

    /// Whether a word starts or ends something such as the `<..>` in `Vec<u8>` and `a::<u8>()`. The
    /// one in `a < b` does not. `is_type` is for words that can only be a type.
    fn change_of_depth(&self, at: usize, left: usize, is_type: bool) -> i32 {
        let before = at.checked_sub(1).filter(|_| at > left);
        let before = before.and_then(|before| self.word(before));
        let is_bracket =
            |before: &str| is_type || before == "::" || before.starts_with(char::is_uppercase);
        match self.word(at) {
            Some("<") if before.is_none_or(is_bracket) => 1,
            Some(">") => -1,
            Some(">>") => -2,
            _ => 0,
        }
    }

    /// Whether a value or type is over before this word, as after the `Key` in `Key name` and after
    /// the `a` in `a -> name`.
    fn starts_another(&self, left: usize, at: usize, is_type: bool) -> bool {
        let Some(before) = at.checked_sub(1).filter(|_| at > left) else {
            return false;
        };
        let word = |at: usize| self.word(at).unwrap_or_default();
        let is_part = |word: &str| {
            (is_name(word) || is_number(word) || is_text(word)) && !JOINS.contains(&word)
        };
        let is_whole = match word(before) {
            // Not after the `#[inline]` of a value.
            "]" => word(self.given.partners[before].saturating_sub(1)) != "#",
            // Not after a `for<'a>`, and in `a > b` it is an operator.
            ">" => is_type && word(left) != "for",
            ")" | "}" | "?" => true,
            // In `&'a str`, the `a` is part of a sign.
            word_before => is_part(word_before) && (before == left || word(before - 1) != "'"),
        };
        match word(at) {
            // `fn(u8) -> u8` has brackets before it.
            "->" => word(before) != ")",
            next => is_whole && is_part(next),
        }
    }

    /// How many words a value has. A `,` ends it, but not the one in `|a, b| a + b`.
    fn value(&self, left: usize) -> Result<usize, No> {
        let mut depth = 0;
        let mut at = left;
        // Whether a value has to come next. Then a `|` starts a closure, and no `a | b`.
        let mut is_start = true;
        while let Some(word) = self.word(at) {
            // The `:` in `'a: loop {}` and `let a: u8 = 1` is no end.
            let is_label = matches!(self.word(left), Some("'" | "let"));
            let is_over = || {
                matches!(word, "," | ";" | "=>" | "@")
                    || word == ":" && !is_label
                    || self.starts_another(left, at, false)
            };
            if is_close(word) || depth == 0 && is_over() {
                break;
            }
            if is_start && matches!(word, "|" | "||") {
                at = self.after_inputs(at).ok_or(No::Unclear)?;
                // `|a| -> Vec<u8> { .. }`
                if self.word(at) == Some("->") {
                    at += 1 + self.up_to(at + 1, |word| word == "{")?;
                }
                continue;
            }
            // `<T as Load>::load()`
            let change = match is_start && word == "<" {
                true => 1,
                false => self.change_of_depth(at, left, false),
            };
            // In `a > b`, no `<` is open.
            if depth + change >= 0 {
                depth += change;
            }
            is_start = !is_end_of_value(word);
            at = self.given.end_of_one(at);
        }
        count_of(at - left, depth)
    }

    /// The word after the `|a, b|` of a closure.
    fn after_inputs(&self, at: usize) -> Option<usize> {
        if self.word(at) == Some("||") {
            return Some(at + 1);
        }
        let mut at = at + 1;
        while self.word(at)? != "|" {
            at = self.given.end_of_one(at);
        }
        Some(at + 1)
    }

    /// How many words a function, type or other item has.
    fn item(&self, left: usize) -> Result<usize, No> {
        let mut at = left;
        while (self.word(at), self.word(at + 1)) == (Some("#"), Some("[")) {
            at = self.given.end_of_one(at + 1);
        }
        at += self.visibility(at);
        let first = self.word(at).ok_or(No::Other)?;
        let ends_with_sign = match first {
            // `const fn` has a body.
            "const" => !matches!(
                self.word(at + 1),
                Some("async" | "extern" | "fn" | "unsafe")
            ),
            "static" | "type" | "use" => true,
            "async" | "enum" | "extern" | "fn" | "impl" | "macro_rules" | "macro_rules!"
            | "mod" | "struct" | "trait" | "union" | "unsafe" => false,
            // It can be a call such as `make!(..);`.
            _ if self.word(at + 1) == Some("!") => return Err(No::Unclear),
            _ => return Err(No::Other),
        };
        while let Some(word) = self.word(at) {
            at = self.given.end_of_one(at);
            if word == ";" || word == "{" && !ends_with_sign {
                return Ok(at - left);
            }
        }
        Err(No::Other)
    }
}

/// Whether something can start with this word, or with one of these signs.
fn can_start_with(word: &str, signs: &[&str]) -> bool {
    let is_plain = is_name(word) || is_number(word) || is_text(word);
    let is_word = is_plain && !NO_START.contains(&word);
    is_word || matches!(word, "(" | "[" | "{") || signs.contains(&word)
}

/// `depth` is how many `<` are still open.
fn count_of(count: usize, depth: i32) -> Result<usize, No> {
    match (count, depth) {
        (0, _) => Err(No::Other),
        (_, 0) => Ok(count),
        _ => Err(No::Unclear),
    }
}

/// Whether a value can end with this word. After `a`, a `|` is an operator, and after `=` it starts
/// a closure. `word` is the first one of a pair of brackets.
fn is_end_of_value(word: &str) -> bool {
    let is_keyword = matches!(
        word,
        "async"
            | "break"
            | "else"
            | "if"
            | "in"
            | "let"
            | "match"
            | "move"
            | "mut"
            | "return"
            | "static"
            | "unsafe"
            | "while"
            | "yield"
    );
    let is_value = is_name(word) || is_number(word) || is_text(word);
    is_value && !is_keyword || matches!(word, "(" | "[" | "{" | "?" | ">" | ">>")
}

fn is_name(word: &str) -> bool {
    word.starts_with(|c: char| c.is_alphabetic() || c == '_') && !is_text(word)
}

fn is_number(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
}

/// Whether it is a literal, or a comment such as `/// ..`, which is the text of a `#[doc = ".."]`.
fn is_text(word: &str) -> bool {
    let is_literal = word.len() > 1 && word.ends_with(['"', '#', '\'']);
    is_literal || word.starts_with("//") || word.starts_with("/*")
}

/// Whether it is something like `=>` or `@`, and no word, text or bracket.
fn is_sign(token: &str) -> bool {
    let is_other = |c: char| c.is_alphanumeric() || "_\"'()[]{},;".contains(c);
    !token.contains(is_other)
}
