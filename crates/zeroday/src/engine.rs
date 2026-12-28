//! Runs the rules.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;

use rayon::prelude::*;
use zeroday_sdk::{FileCx, Finding, Findings, Found, Notes, ProjectCx, RuleRun, Sources};

use crate::problem::Problem;
use crate::rule::Rule;

/// What the rules found.
#[derive(Default)]
pub struct Outcome {
    /// Each finding with the number of its rule.
    pub findings: Vec<(usize, Finding)>,
    /// What each rule noted.
    pub notes: Vec<Notes>,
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
///
/// With `is_strict`, settings that can hide a bug are ignored.
pub fn run_rules(rules: &[Rule], sources: &Sources, is_strict: bool) -> Outcome {
    let mut outcome = Outcome::default();
    for (number, rule) in rules.iter().enumerate() {
        let run = RuleRun::new(is_strict);
        let cx = ProjectCx::new(sources, &run);
        let files: Vec<FileCx> = cx.files().collect();
        let mut runs: Vec<Run> = files
            .par_iter()
            .map(|file| {
                Run::of(rule, file.path(), MAX_IN_FILE, |out| {
                    rule.plugin.check_file(file, out)
                })
            })
            .collect();
        runs.push(Run::of(rule, ".", MAX_IN_PROJECT, |out| {
            rule.plugin.check_project(&cx, out)
        }));
        outcome.notes.push(run.take());

        let crashed = runs.iter().filter(|run| run.crash.is_some()).count();
        if let Some(first) = runs.iter().find(|run| run.crash.is_some()) {
            let times = match crashed {
                1 => String::new(),
                _ => format!(" {crashed} times, first here"),
            };
            let message = first.crash.as_deref().unwrap_or_default();
            outcome.crashes.push(Problem {
                path: first.path.to_owned(),
                what: format!("rule {} crashed{times}: {message}", rule.id),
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
                        rule.id,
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
    fn of(rule: &Rule, path: &'a str, limit: usize, check: impl FnOnce(&mut Findings)) -> Self {
        let mut out = Findings::new(limit, rule.plugin.include_tests());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_gives_its_message() {
        let error = catch(|| panic!("oh no {}", 1)).unwrap_err();
        assert!(error.starts_with("oh no 1 at "), "{error}");
        assert_eq!(catch(|| ()), Ok(()));
    }
}
