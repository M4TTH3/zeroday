//! Runs the rules.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;

use rayon::prelude::*;
use zeroday_ast::{Span, Tree, Unread, Why};
use zeroday_sdk::{FileCx, Finding, Findings, Found, Plugin, ProjectCx, Sources};

use crate::scan::Problem;

/// What the rules found.
#[derive(Default)]
pub struct Outcome {
    /// Each finding with the number of its rule.
    pub findings: Vec<(usize, Finding)>,
    /// One entry for each rule that crashed.
    pub crashes: Vec<Problem>,
    /// Rules that found too much.
    pub problems: Vec<Problem>,
    /// How many findings were left out because they are in test code.
    pub skipped_in_tests: usize,
    /// How many were left out because there were too many.
    pub dropped: usize,
}

/// How much one rule can find in one file, and in all of them together. More
/// than this is a mistake in the rule, or somebody trying to fill the disk.
const MAX_IN_FILE: usize = 1_000;
const MAX_IN_PROJECT: usize = 10_000;

/// Runs work on threads with enough stack for deeply nested code.
pub fn with_big_stacks<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    const STACK: usize = 32 * 1024 * 1024;
    rayon::ThreadPoolBuilder::new()
        .stack_size(STACK)
        .build()
        .expect("the system can start threads")
        .install(work)
}

/// Runs every rule on every file. If a rule crashes, the others go on.
pub fn run_rules(rules: &[&dyn Plugin], sources: &Sources) -> Outcome {
    let mut outcome = Outcome::default();
    let cx = ProjectCx::new(sources);
    let files: Vec<FileCx> = cx.files().collect();
    for (number, rule) in rules.iter().enumerate() {
        let mut runs: Vec<Run> = files
            .par_iter()
            .map(|file| {
                Run::of(*rule, file.path(), MAX_IN_FILE, |out| {
                    rule.check_file(file, out)
                })
            })
            .collect();
        runs.push(Run::of(*rule, ".", MAX_IN_PROJECT, |out| {
            rule.check_project(&cx, out)
        }));

        let crashed = runs.iter().filter(|run| run.crash.is_some()).count();
        if let Some(first) = runs.iter().find(|run| run.crash.is_some()) {
            let times = match crashed {
                1 => String::new(),
                _ => format!(" {crashed} times, first here"),
            };
            let message = first.crash.as_deref().unwrap_or_default();
            outcome.crashes.push(Problem {
                path: first.path.to_owned(),
                what: format!("rule {} crashed{times}: {message}", rule.id()),
            });
        }
        let mut room = MAX_IN_PROJECT;
        for mut run in runs {
            let kept = run.found.findings.len().min(room);
            room -= kept;
            run.found.dropped += run.found.findings.split_off(kept).len();
            outcome.skipped_in_tests += run.found.in_tests;
            outcome.dropped += run.found.dropped;
            if run.found.dropped > 0 {
                outcome.problems.push(Problem {
                    path: run.path.to_owned(),
                    what: format!(
                        "rule {} found too much, so {} of {} findings were dropped",
                        rule.id(),
                        run.found.dropped,
                        kept + run.found.dropped
                    ),
                });
            }
            let findings = run.found.findings.into_iter();
            outcome
                .findings
                .extend(findings.map(|finding| (number, finding)));
        }
    }
    hide_secrets(&mut outcome.findings, sources);
    outcome
}

/// A message can say anything, so secrets are searched for in all of it. The
/// code of a finding never has any.
fn hide_secrets(findings: &mut [(usize, Finding)], sources: &Sources) {
    let mut files: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (number, (_, finding)) in findings.iter().enumerate() {
        let steps = finding.steps().iter().map(|step| step.path());
        for path in steps.chain([finding.path()]) {
            let numbers = files.entry(path.to_owned()).or_default();
            if numbers.last() != Some(&number) {
                numbers.push(number);
            }
        }
    }
    for (path, numbers) in files {
        let Some(file) = sources.open(&path) else {
            continue;
        };
        for number in numbers {
            let finding = &mut findings[number].1;
            finding.set_message(file.hide_in(finding.message()));
        }
    }
}

/// What one rule did with one file, or with the whole project.
struct Run<'a> {
    path: &'a str,
    found: Found,
    crash: Option<String>,
}

impl<'a> Run<'a> {
    fn of(
        rule: &dyn Plugin,
        path: &'a str,
        limit: usize,
        check: impl FnOnce(&mut Findings),
    ) -> Self {
        let mut out = Findings::new(limit, rule.include_tests());
        let crash = catch(|| check(&mut out)).err();
        Run {
            path,
            found: out.finish(),
            crash,
        }
    }
}

thread_local! {
    static CATCHING: Cell<bool> = const { Cell::new(false) };
    static MESSAGE: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Runs something that may panic. Gives the message instead of printing it.
pub fn catch<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !CATCHING.get() {
                return usual(info);
            }
            let message = info.payload_as_str().unwrap_or("no message");
            let place = info
                .location()
                .map(|at| format!(" at {}:{}", at.file(), at.line()));
            MESSAGE.set(format!("{message}{}", place.unwrap_or_default()));
        }));
    });
    let before = CATCHING.replace(true);
    let result = catch_unwind(AssertUnwindSafe(work));
    CATCHING.set(before);
    result.map_err(|_| MESSAGE.take())
}

/// Says which parts of a file could not be fully read.
pub fn describe_unread(tree: &Tree, unread: &[Unread]) -> Vec<String> {
    let mut broken: Vec<(usize, usize)> = Vec::new();
    let mut deep = Vec::new();
    let mut other = Vec::new();
    let mut missing = Vec::new();
    let mut problems = Vec::new();
    let mut macros = Vec::new();
    let lines = |span: Span| {
        let last = span.end.saturating_sub(1).max(span.start);
        (tree.line(span.start), tree.line(last))
    };
    for unread in unread {
        match unread.why {
            Why::Macro(name) => {
                macros.push(format!("{} on line {}", tree.text(name), lines(name).0));
            }
            Why::TooDeep => deep.push(format!("line {}", lines(unread.span).0)),
            Why::OtherFile => other.push(format!("line {}", lines(unread.span).0)),
            Why::NotFound => missing.push(format!("line {}", lines(unread.span).0)),
            Why::TooSlow => problems.push("took too long to read".to_owned()),
            Why::TooManyNames => {
                problems.push("has too many imports to look up every name".to_owned());
            }
            Why::Syntax => {
                let (first, last) = lines(unread.span);
                match broken.last_mut() {
                    Some(previous) if first <= previous.1 + 1 => {
                        previous.1 = previous.1.max(last);
                    }
                    _ => broken.push((first, last)),
                }
            }
        }
    }
    let broken = broken.iter().map(|(first, last)| match first == last {
        true => format!("line {first}"),
        false => format!("lines {first} to {last}"),
    });
    for (what, places) in [
        ("could not read", broken.collect()),
        ("could not fully read the macro", macros),
        ("code is nested too deeply on", deep),
        ("loads code that is not in a .rs file on", other),
        ("uses a module without a file on", missing),
    ] {
        if !places.is_empty() {
            problems.push(format!("{what} {}", list(places)));
        }
    }
    problems
}

/// Joins texts with commas. Only shows the first few.
fn list(mut items: Vec<String>) -> String {
    const SHOWN: usize = 5;
    if items.len() > SHOWN {
        let more = items.len() - SHOWN;
        items.truncate(SHOWN);
        items.push(format!("{more} more"));
    }
    items.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unread(code: &str) -> Vec<String> {
        let tree = zeroday_rust::read(code.to_owned());
        describe_unread(&tree, tree.unread())
    }

    #[test]
    fn unread_parts_read_like_words() {
        assert_eq!(unread("fn f() {}"), Vec::<String>::new());
        assert_eq!(unread("fn f() { let x = 1 }"), ["could not read line 1"]);
        assert_eq!(
            unread("fn f() {\n select! { a = b => c }\n}"),
            ["could not fully read the macro select on line 2"]
        );
        let deep = format!("fn f() {{ {}x{} }}", "(".repeat(300), ")".repeat(300));
        let result = with_big_stacks(|| unread(&deep));
        assert_eq!(result, ["code is nested too deeply on line 1"]);
    }

    #[test]
    fn broken_lines_stay_inside_the_file() {
        let problems = unread("fn a() {}\nfn b( {\n    x\n}\n");
        assert!(!problems[0].contains('5'), "{problems:?}");
    }

    #[test]
    fn a_long_list_is_cut() {
        let items = (1..=7).map(|n| n.to_string()).collect();
        assert_eq!(list(items), "1, 2, 3, 4, 5, 2 more");
    }

    #[test]
    fn a_panic_gives_its_message() {
        let error = catch(|| panic!("oh no {}", 1)).unwrap_err();
        assert!(error.starts_with("oh no 1 at "), "{error}");
        assert_eq!(catch(|| ()), Ok(()));
    }
}
