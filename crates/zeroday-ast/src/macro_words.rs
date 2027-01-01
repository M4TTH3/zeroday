//! Whether a macro only runs the code that it gets.
//!
//! `macro_rules! with { ($x:ident, $b:block) => { let $x = $x.get(); $b } }` does. With
//! `$x.push_str(&$b)`, something from the code gets into the variable. There are too many ways to
//! do that, so this only says yes for the ways that are surely fine.

use std::collections::{HashMap, HashSet};

use crate::format;
use crate::std_methods::can_change_by_name;
use crate::{CallFact, Libraries};

/// The kinds of inputs that can be code, apart from `block`.
const CODE: &[&str] = &["expr", "expr_2021", "stmt", "tt"];

/// How many words before some code matter. Without an end, long macros would take too long.
const MAX_WORDS: usize = 500;

/// The words of a macro, and which brackets belong together.
pub(crate) struct Words<'t> {
    pub all: Vec<&'t str>,
    /// For each word, the bracket that is open there.
    around: Vec<Option<usize>>,
    /// For each bracket, the other one.
    partners: Vec<usize>,
}

/// Where a value goes.
enum Goes {
    /// It is what the macro gives, or nobody uses it.
    Out,
    /// Into new variables, which get their names here.
    Into(Vec<usize>),
    Unknown,
}

impl<'t> Words<'t> {
    pub fn new(all: Vec<&'t str>) -> Self {
        let mut around = Vec::with_capacity(all.len());
        let mut partners: Vec<usize> = (0..all.len()).collect();
        let mut opened = Vec::new();
        for (at, &word) in all.iter().enumerate() {
            if matches!(word, ")" | "]" | "}")
                && let Some(open) = opened.pop()
            {
                partners[at] = open;
                partners[open] = at;
            }
            around.push(opened.last().copied());
            if matches!(word, "(" | "[" | "{") {
                opened.push(at);
            }
        }
        Words {
            all,
            around,
            partners,
        }
    }

    /// Each `($x:expr) => { .. }` of the macro by itself, as the names of one say nothing about
    /// another one.
    pub fn arms(&self) -> Vec<Words<'t>> {
        let outer = self.all.iter().position(|&word| word == "{" || word == "(");
        let is_arrow = |&at: &usize| self.all[at] == "=>" && self.around[at] == outer;
        let arrows = (0..self.all.len()).filter(is_arrow);
        let arms = arrows.filter_map(|arrow| {
            let start = self.partners[arrow.checked_sub(1)?].min(arrow);
            let end = self.partners[(arrow + 1).min(self.all.len() - 1)].max(arrow);
            Some(Words::new(self.all[start..=end].to_vec()))
        });
        arms.collect()
    }

    /// The other bracket for this one.
    pub fn partner(&self, bracket: usize) -> usize {
        self.partners[bracket]
    }

    /// The name of the macro that gets this word, as in `add!($x)`.
    pub fn given_to(&self, at: usize) -> Option<&'t str> {
        let mut opened = std::iter::successors(self.around[at], |&open| self.around[open]);
        opened.find_map(|open| self.macro_before(open).map(|name| self.all[name]))
    }

    /// Whether nothing from the code that this arm gets ends up in something else. For the macros that
    /// `is_own` knows, somebody else has to look at what they do.
    pub fn only_run_code(&self, libraries: &Libraries, is_own: impl Fn(&str) -> bool) -> bool {
        let mut uses: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut inputs = Vec::new();
        for (at, &word) in self.all.iter().enumerate() {
            match self.all[at + 1..] {
                [":", kind, ..] if is_input(word) && (kind == "block" || CODE.contains(&kind)) => {
                    inputs.push((word, kind));
                }
                _ => uses.entry(word).or_default().push(at),
            }
            // `"{name}"` uses the `name`.
            let holes = format::holes(word).into_iter();
            for hole in holes.filter(|_| word.contains('"')) {
                let name = word[hole].split(':').next().unwrap_or_default();
                uses.entry(name).or_default().push(at);
            }
        }
        let has_block = inputs.iter().any(|&(_, kind)| kind == "block");
        inputs.retain(|&(_, kind)| !has_block || kind == "block");
        let mut todo: Vec<&str> = inputs.into_iter().map(|(name, _)| name).collect();
        let mut seen: HashSet<&str> = todo.iter().copied().collect();
        let mut new_names = HashSet::new();
        while let Some(name) = todo.pop() {
            for &at in uses.get(name).into_iter().flatten() {
                let is_field = matches!(self.all[..at], [.., "."]);
                if is_field || new_names.contains(&at) {
                    continue;
                }
                match self.goes(at, libraries, &is_own) {
                    Goes::Out => {}
                    Goes::Into(new) => {
                        let names = new.iter().map(|&at| self.all[at]);
                        todo.extend(names.filter(|name| seen.insert(name)));
                        new_names.extend(new);
                    }
                    Goes::Unknown => return false,
                }
            }
        }
        true
    }

    /// Where the value of one word goes. This looks at larger and larger code around it.
    fn goes(&self, at: usize, libraries: &Libraries, is_own: &impl Fn(&str) -> bool) -> Goes {
        let only_looks = |name| libraries.of_macro(name).is(CallFact::OnlyLooks);
        if let [".", "is_ok" | "is_err" | "is_some" | "is_none", ..] = self.all[at + 1..] {
            return Goes::Out;
        }
        let (mut start, mut end) = (at, at);
        loop {
            let open = self.around[start];
            if let Some(open) = open
                && let Some(name) = self.macro_before(open)
                && let is_own = is_own(self.all[name])
                && (is_own || only_looks(self.all[name]))
            {
                // The other macro does not have to know that there is code in a variable.
                if is_own && !is_input(self.all[at]) {
                    return Goes::Unknown;
                }
                (start, end) = (self.start_of_path(name), self.partners[open]);
                continue;
            }
            let Some(mut part) = self.start_of_part(start) else {
                return Goes::Unknown;
            };
            // `#[cfg(unix)] { .. }`
            while let ["#", "[", ..] = self.all[part..start] {
                part = self.partners[part + 1].clamp(part, start - 1) + 1;
            }
            let head = &self.all[part..start];
            let next = self.next(end);
            if let [.., "match"] = head {
                return self.names_in_arms(next);
            }
            if !self.is_new_start(next) {
                return Goes::Unknown;
            }
            match head {
                ["let", "_", "=", ..] => return Goes::Out,
                ["let", "mut", name, ":" | "=", ..] if !is_input(name) => {
                    return Goes::Into(vec![part + 2]);
                }
                ["let", name, ":" | "=", ..] if !is_input(name) => {
                    return Goes::Into(vec![part + 1]);
                }
                ["let", ..] => return Goes::Unknown,
                _ => {}
            }
            if !is_run(head) {
                return Goes::Unknown;
            }
            let Some(open) = open.filter(|&open| !self.is_whole(open)) else {
                return Goes::Out;
            };
            match self.code_with(open, head) {
                Some(larger) => (start, end) = larger,
                None => return Goes::Unknown,
            }
        }
    }

    /// The start and end of the code that has the same value as what is in a bracket, after the
    /// words in `head`. `None` if it can be something else, such as a call that gets the value.
    fn code_with(&self, open: usize, head: &[&str]) -> Option<(usize, usize)> {
        let end = self.partners[open];
        if let Some(name) = self.macro_before(open) {
            return match self.all[name] {
                "write" | "writeln" => None,
                // `paste! { .. }`
                _ => (self.all[open] == "{").then_some((open, end)),
            };
        }
        if self.all[open] == "{" {
            return Some((open, end));
        }
        let before = open.checked_sub(1).filter(|_| self.all[open] == "(")?;
        match self.all[before] {
            // `$( .. ),*`
            "$" => {
                let mut rest = self.all[end..].iter().take(3);
                let sign = rest.position(|word| matches!(*word, "*" | "+" | "?"));
                Some((before, end + sign.unwrap_or_default()))
            }
            "Ok" | "Some" | "Err" if head.is_empty() => Some((before, end)),
            // `$conn.run(|conn| $code)` runs it, and does not keep what it gives.
            name => {
                let is_closure = matches!(head, [.., "|" | "||" | "async" | "move"]);
                let is_given = self.all[open..end]
                    .windows(2)
                    .any(|two| two == ["&", "mut"]);
                let is_fine = is_closure && !is_given && only_runs(name);
                is_fine.then(|| (self.start_of_path(before), end))
            }
        }
    }

    /// The name of the macro that gets what is in this bracket.
    fn macro_before(&self, open: usize) -> Option<usize> {
        let is_macro = matches!(self.all[..open], [.., _, "!"]);
        is_macro.then(|| open - 2)
    }

    /// Whether this bracket is around all of what the arm gives.
    fn is_whole(&self, open: usize) -> bool {
        self.around[open].is_none() && matches!(self.all[..open], [.., "=>"])
    }

    /// The first word of the statement or input that this is in. `None` if that is too far away.
    fn start_of_part(&self, at: usize) -> Option<usize> {
        let mut start = at;
        for _ in 0..MAX_WORDS {
            let Some(before) = start.checked_sub(1) else {
                return Some(start);
            };
            match self.all[before] {
                ";" | "," | "=>" | "(" | "[" | "{" => return Some(start),
                "}" if !matches!(self.all[start], "else" | "." | "?" | "=>" | "if" | "|") => {
                    return Some(start);
                }
                _ => start = self.partners[before].min(before),
            }
        }
        None
    }

    /// The start of `self.pool` for the `pool`, and of `a::b` for the `b`.
    fn start_of_path(&self, name: usize) -> usize {
        let mut start = name;
        while let [.., _, "." | "::"] = self.all[..start] {
            start = self.partners[start - 2].min(start - 2);
            if self.all[start] == "(" && start > 0 {
                start -= 1;
            }
        }
        start
    }

    /// The word after a value that ends here, and after what only opens it.
    fn next(&self, end: usize) -> usize {
        let mut next = end + 1;
        loop {
            next = match self.all.get(next..).unwrap_or_default() {
                ["?", ..] => next + 1,
                [".", "await", ..] => next + 2,
                [".", "unwrap" | "expect", "(", ..] => self.partners[next + 2] + 1,
                _ => return next,
            }
        }
    }

    /// Whether the value before this word is over, and nothing more happens with it.
    fn is_new_start(&self, next: usize) -> bool {
        match self.all.get(next..).unwrap_or_default() {
            [] | [";" | "," | ")" | "}" | "#", ..] => true,
            ["as", ..] => false,
            // The next statement or arm, after a block.
            [word, ..] => {
                let is_new = |a: char| a.is_alphanumeric() || matches!(a, '_' | '$' | '"');
                word.starts_with(is_new)
            }
        }
    }

    /// The variables that a `match` makes, if this bracket is around its arms.
    fn names_in_arms(&self, open: usize) -> Goes {
        if self.all.get(open) != Some(&"{") {
            return Goes::Unknown;
        }
        let mut names = Vec::new();
        for at in open + 1..self.partners[open] {
            if self.all[at] == "=>" && self.around[at] == Some(open) {
                let Some(start) = self.start_of_part(at) else {
                    return Goes::Unknown;
                };
                let pattern = self.all[start..at].iter();
                let end = start + pattern.take_while(|&&word| word != "if").count();
                if self.all[start..end].iter().any(|word| is_input(word)) {
                    return Goes::Unknown;
                }
                let is_name = |&at: &usize| {
                    let name = self.all[at].trim_start_matches('_');
                    name.starts_with(char::is_lowercase)
                };
                names.extend((start..end).filter(is_name));
            }
        }
        Goes::Into(names)
    }
}

/// Whether this is `$x`, and not the `$` of `$( .. )*`.
pub(crate) fn is_input(word: &str) -> bool {
    let name = word.strip_prefix('$').unwrap_or_default();
    let is_word = name.chars().all(|c| c.is_alphanumeric() || c == '_');
    is_word && !matches!(name, "" | "crate")
}

/// Whether code after these words is only run, such as the block after `if a > 3`.
fn is_run(before: &[&str]) -> bool {
    match before {
        [] => true,
        ["if" | "while" | "for" | "match", .., last] => {
            let ends_a_value = |a: char| a.is_alphanumeric() || matches!(a, '_' | ')' | ']' | '"');
            let is_word = matches!(*last, "if" | "in" | "match" | "while");
            *last == "else" || last.ends_with(ends_a_value) && !is_word
        }
        [.., last] => {
            let runs_it = matches!(
                *last,
                "|" | "||" | "async" | "else" | "loop" | "move" | "return" | "unsafe" | "!"
            );
            runs_it && !before.iter().any(|word| word.ends_with("="))
        }
    }
}

/// Whether a function with this name runs a closure and gives back what that gives, as
/// `block_in_place` and `conn.with_timeout` do. Others can keep it, as `or_insert_with` does.
fn only_runs(name: &str) -> bool {
    let runs = |word| {
        matches!(
            word,
            "block"
                | "call"
                | "catch"
                | "exec"
                | "in"
                | "interact"
                | "measure"
                | "retry"
                | "run"
                | "scope"
                | "spawn"
                | "time"
                | "timeout"
                | "transaction"
                | "with"
        )
    };
    let keeps = |word| {
        can_change_by_name(word)
            || matches!(word, "alter" | "get" | "init" | "modify" | "or" | "write")
    };
    name.split('_').any(runs) && !name.split('_').any(keeps)
}

#[cfg(test)]
mod tests {
    use super::Words;
    use crate::Libraries;

    /// Nobody checks the words of a macro that is never used, so brackets can be missing.
    #[test]
    fn odd_words_come_to_an_end() {
        for text in [
            "( . x ( || $b ) )",
            "} ) $b :: ( $b",
            "{ . . $b . unwrap (",
            "$b ! ( $b ! ( $b",
            "match $b {",
            "$b",
            "# [ $b",
            "# [ { $b",
        ] {
            let text = format!("macro_rules ! m {{ ( $b : block ) => {{ {text} }} ; }}");
            let words = Words::new(text.split(' ').collect());
            for words in words.arms().into_iter().chain([words]) {
                words.only_run_code(&Libraries::none(), |_| true);
                words.only_run_code(&Libraries::none(), |_| false);
            }
        }
    }
}
