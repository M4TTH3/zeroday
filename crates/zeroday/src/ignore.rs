//! Finds comments that ignore an issue, such as
//! `// zeroday: allow(unwrap) the router already checked this ID`.
//!
//! A comment is for the code on its own line. If it has the line for itself, it is
//! for the next line of code.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use zeroday_ast::{Span, Tree};
use zeroday_sdk::{Finding, Sources};

use crate::problem::{Problem, list};
use crate::rule::Rule;

pub const START: &str = "zeroday:";

/// A comment for one rule.
struct Comment {
    rule: String,
    /// Why the issue is fine. Without a reason, the comment does not count.
    reason: String,
    /// The line it is on, and the line it is for. The first is 1.
    line: usize,
    target: usize,
}

/// The comments in one file.
#[derive(Default)]
struct Comments {
    all: Vec<Comment>,
    /// The lines of those that nobody can understand.
    unclear: Vec<usize>,
}

/// What the comments do.
pub struct Ignored {
    /// For each finding, why somebody ignored it.
    pub reasons: Vec<Option<String>>,
    /// Comments that do nothing. They could hide a new issue later.
    pub problems: Vec<Problem>,
}

/// Looks for comments about these findings. Each comes with the number of its
/// rule.
pub fn find(
    rules: &[Rule],
    left_out: &[&str],
    findings: &[(usize, Finding)],
    sources: &Sources,
) -> Ignored {
    let mut by_file: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (_, file) in sources.project().files() {
        if file.tree.source().contains(START) {
            by_file.entry(&file.path).or_default();
        }
    }
    for (number, (_, finding)) in findings.iter().enumerate() {
        by_file.entry(finding.path()).or_default().push(number);
    }
    let mut ignored = Ignored {
        reasons: vec![None; findings.len()],
        problems: Vec::new(),
    };
    for (path, numbers) in by_file {
        let tree = sources.project().find(path);
        let tree = tree.map(|file| &sources.project().file(file).tree);
        let file = match tree {
            Some(tree) if !tree.source().contains(START) => continue,
            _ => sources.open(path),
        };
        let Some(file) = file.filter(|file| file.text.contains(START)) else {
            continue;
        };
        let comments = match tree {
            Some(tree) => in_rust(tree),
            None => in_text(&file.text),
        };
        let mut places: HashMap<(&str, usize), usize> = HashMap::new();
        for (index, comment) in comments.all.iter().enumerate() {
            places
                .entry((&comment.rule, comment.target))
                .or_insert(index);
        }
        let place = |rule: usize, line| places.get(&(rules[rule].id, line)).copied();
        let mut is_used = vec![false; comments.all.len()];
        let mut found = Vec::new();
        let mut in_chains: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
        for number in numbers {
            let (rule, finding) = &findings[number];
            if let Some(index) = place(*rule, finding.line()) {
                is_used[index] = true;
                found.push((number, index));
            } else if let Some(tree) = tree
                && let Some(index) = place(*rule, tree.line(finding.range().start as u32))
            {
                // A long chain of calls is reported at the name of the method.
                let line = in_chains.entry((index, finding.line()));
                line.or_default().push(number);
            }
        }
        // The next one counts, and not the whole chain.
        for ((index, _), numbers) in in_chains {
            if !std::mem::replace(&mut is_used[index], true) {
                found.extend(numbers.into_iter().map(|number| (number, index)));
            }
        }
        for (number, index) in found {
            let reason = &comments.all[index].reason;
            ignored.reasons[number] = (!reason.is_empty()).then(|| file.hide_in(reason));
        }
        let about = About {
            path,
            rules,
            left_out,
        };
        // Other files are full of text that only looks like a comment.
        let problems = about.problems(&comments, &is_used, tree.is_some());
        ignored.problems.extend(problems);
    }
    ignored
}

/// The file that some comments are in, and the rules there are.
struct About<'a> {
    path: &'a str,
    rules: &'a [Rule<'a>],
    /// Rules that did not run, so nobody knows if a comment for them is still needed.
    left_out: &'a [&'a str],
}

impl About<'_> {
    /// What is wrong with the comments. `all` also gives those that are not about
    /// a finding.
    fn problems(&self, comments: &Comments, is_used: &[bool], all: bool) -> Vec<Problem> {
        let is_known = |comment: &Comment| self.rules.iter().any(|rule| rule.id == comment.rule);
        let [mut without_reason, mut without_rule, mut unused] = [const { Vec::new() }; 3];
        for (comment, &is_used) in comments.all.iter().zip(is_used) {
            if comment.reason.is_empty() && (all || is_used) {
                without_reason.push(comment.line);
            } else if self.left_out.contains(&&*comment.rule) {
                continue;
            } else if all && !is_known(comment) {
                without_rule.push(comment.line);
            } else if all && !is_used {
                unused.push(comment.line);
            }
        }
        let unclear = if all { &comments.unclear[..] } else { &[] };
        let problems = [
            (
                &without_reason[..],
                "ignores an issue without a reason, which does not count,",
            ),
            (&without_rule[..], "ignores a rule that does not exist"),
            (&unused[..], "ignores an issue that is not there"),
            (
                unclear,
                "has a comment that does not look like `zeroday: allow(rule) reason`",
            ),
        ];
        let problems = problems.into_iter().filter(|(lines, _)| !lines.is_empty());
        problems
            .map(|(lines, what)| {
                let lines = lines.iter().map(|line| format!("line {line}")).collect();
                Problem {
                    path: self.path.to_owned(),
                    what: format!("{what} on {}", list(lines)),
                }
            })
            .collect()
    }
}

/// The comments in Rust code. Examples in the docs of a function do not count.
fn in_rust(tree: &Tree) -> Comments {
    let text = tree.source();
    let is_doc = |text: &str| {
        let is_two = |start: &str| text.starts_with(start) && !text.starts_with("////");
        ["///", "//!", "/**", "/*!"].into_iter().any(is_two)
    };
    let is_code = |line: &str| {
        // Other code can be behind an attribute.
        let is_attribute = line.starts_with('#') && line.ends_with(']');
        !line.starts_with("//") && !is_attribute
    };
    let mut lines = Lines::of(text, is_code);
    let mut comments = Comments::default();
    for &Span { start, end } in tree.comments() {
        let content = &text[start as usize..end as usize];
        if is_doc(content) {
            continue;
        }
        let content = content.trim_start_matches(['/', '*']);
        if let Some(rest) = content.trim_start().strip_prefix(START) {
            let line = tree.line(start);
            let target = match lines.has_only(line, start as usize..end as usize) {
                true => lines.next_code(line),
                false => line,
            };
            comments.add(rest, line, target);
        }
    }
    comments
}

/// The comments in any other file. Nobody knows what a comment looks like there,
/// so letters before it mean that it is at the end of a line.
fn in_text(text: &str) -> Comments {
    let is_alone = |before: &str| !before.contains(char::is_alphanumeric);
    let is_code = move |line: &str| {
        line.split_once(START)
            .is_none_or(|(before, _)| !is_alone(before))
    };
    let mut lines = Lines::of(text, is_code);
    let mut comments = Comments::default();
    for (index, content) in text.lines().enumerate() {
        if let Some((before, rest)) = content.split_once(START) {
            let line = index + 1;
            let target = match is_alone(before) {
                true => lines.next_code(line),
                false => line,
            };
            comments.add(rest, line, target);
        }
    }
    comments
}

impl Comments {
    /// Reads what comes after `zeroday:`.
    fn add(&mut self, rest: &str, line: usize, target: usize) {
        // Each rule and each finding gets a copy of the reason.
        const MAX_RULES: usize = 20;
        const MAX_REASON: usize = 500;

        let inside = rest.trim_start().strip_prefix("allow(");
        let inside = inside.and_then(|inside| inside.split_once(')'));
        let Some((names, reason)) = inside.filter(|(names, _)| {
            let mut names = names.split(',');
            names.clone().nth(MAX_RULES).is_none() && names.all(|name| !name.trim().is_empty())
        }) else {
            self.unclear.push(line);
            return;
        };
        let reason = reason.lines().next().unwrap_or_default().trim();
        let reason = ["*/", "-->"]
            .iter()
            .fold(reason, |reason, end| reason.trim_end_matches(end));
        let reason = reason.trim_matches([' ', ':', '-']);
        let reason: String = reason.chars().take(MAX_REASON).collect();
        for name in names.split(',') {
            self.all.push(Comment {
                rule: name.trim().to_owned(),
                reason: reason.clone(),
                line,
                target,
            });
        }
    }
}

/// The lines of a file.
struct Lines<'a, F> {
    text: &'a str,
    /// Where each line starts.
    starts: Vec<usize>,
    /// Whether a line has code on it. Empty ones never do.
    is_code: F,
    /// For each line, the next one with code. Filled in when somebody asks.
    next: Vec<usize>,
}

impl<'a, F: Fn(&str) -> bool> Lines<'a, F> {
    fn of(text: &'a str, is_code: F) -> Self {
        let ends = text.match_indices('\n').map(|(at, _)| at + 1);
        Lines {
            text,
            starts: std::iter::once(0).chain(ends).collect(),
            is_code,
            next: Vec::new(),
        }
    }

    /// The text of a line, counted from 1, and where it starts.
    fn line(&self, number: usize) -> (usize, &'a str) {
        let start = self.starts[number - 1];
        let end = self.starts.get(number).copied();
        (start, &self.text[start..end.unwrap_or(self.text.len())])
    }

    /// Whether there is nothing else on a line than this part of the file.
    fn has_only(&self, number: usize, part: Range<usize>) -> bool {
        let (start, line) = self.line(number);
        let before = &line[..part.start - start];
        let after = line.get(part.end - start..).unwrap_or_default();
        before.trim().is_empty() && after.trim().is_empty()
    }

    /// The next line with code. For the last one, a line that does not exist.
    fn next_code(&mut self, line: usize) -> usize {
        if self.next.is_empty() {
            let last = self.starts.len();
            let mut next = last + 1;
            self.next = vec![next; last + 1];
            for number in (1..=last).rev() {
                self.next[number] = next;
                let content = self.line(number).1.trim();
                if !content.is_empty() && (self.is_code)(content) {
                    next = number;
                }
            }
        }
        self.next[line]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule, the reason and the target of each comment.
    fn read(comments: &Comments) -> Vec<(&str, &str, usize)> {
        let all = comments.all.iter();
        all.map(|c| (&*c.rule, &*c.reason, c.target)).collect()
    }

    fn rust(code: &str) -> Comments {
        in_rust(&zeroday_rust::read(code.to_owned()))
    }

    #[test]
    fn a_comment_is_for_its_own_or_the_next_line() {
        let code = "fn f() {\n    // zeroday: allow(a) one\n    // zeroday: allow(b, c): two\n\n    // More.\n    #[cfg(unix)]\n    x(); // zeroday: allow(d) three\n}";
        let expected = [
            ("a", "one", 7),
            ("b", "two", 7),
            ("c", "two", 7),
            ("d", "three", 7),
        ];
        assert_eq!(read(&rust(code)), expected);
    }

    #[test]
    fn only_real_comments_count() {
        for code in [
            "/// // zeroday: allow(a) an example\nfn f() {}",
            "//! zeroday: allow(a) an example\nfn f() {}",
            "fn f() { \"// zeroday: allow(a) a text\"; }",
            "// See zeroday: allow(a) x\nfn f() {}",
        ] {
            let comments = rust(code);
            assert!(
                comments.all.is_empty() && comments.unclear.is_empty(),
                "{code}"
            );
        }
        let block = rust("/* zeroday: allow(a) why */ fn f() {}");
        assert_eq!(read(&block), [("a", "why", 1)]);
    }

    #[test]
    fn unclear_comments_are_kept_apart() {
        for code in [
            "// zeroday: ignore(a) x",
            "// zeroday: allow a",
            "// zeroday: allow(a",
        ] {
            assert_eq!(rust(code).unclear, [1], "{code}");
        }
        assert_eq!(read(&rust("// zeroday: allow(a)")), [("a", "", 2)]);
    }

    #[test]
    fn other_files_have_other_comments() {
        let text = "-- zeroday: allow(a) one\nDROP TABLE x;\nport = 1 # zeroday: allow(b) two\n<!-- zeroday: allow(c) three -->\n<a>";
        let expected = [("a", "one", 2), ("b", "two", 3), ("c", "three", 5)];
        assert_eq!(read(&in_text(text)), expected);
    }

    #[test]
    fn many_comments_are_fast() {
        let text = "// zeroday: allow(a) x\n".repeat(200_000);
        let start = zeroday_rust::thread_time();
        assert_eq!(in_text(&text).all.len(), 200_000);
        let time = zeroday_rust::thread_time() - start;
        assert!(time.as_secs() < 20, "{time:?}");
    }
}
