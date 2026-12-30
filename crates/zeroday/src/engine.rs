//! Runs the rules.

use std::collections::BTreeMap;

use rayon::prelude::*;
use zeroday_sdk::{FileCx, Finding, Findings, Found, Notes, Options, ProjectCx, RuleRun, Sources};

use crate::crash::catch;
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

/// How many rules run side by side. Each needs memory for what it follows.
const AT_ONCE: usize = 4;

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
/// Each rule says by itself whether it wants to see tests.
pub fn run_rules(rules: &[Rule], sources: &Sources, options: Options) -> Outcome {
    let mut outcome = Outcome::default();
    for (first, rules) in (0..).step_by(AT_ONCE).zip(rules.chunks(AT_ONCE)) {
        let runs = rules
            .par_iter()
            .map(|rule| Outcome::of(rule, sources, options));
        for (number, run) in (first..).zip(runs.collect::<Vec<_>>()) {
            outcome.add(number, run);
        }
    }
    hide_secrets(&mut outcome.findings, sources);
    outcome
}

impl Outcome {
    fn add(&mut self, rule: usize, other: Self) {
        let findings = other.findings.into_iter();
        self.findings
            .extend(findings.map(|(_, finding)| (rule, finding)));
        self.notes.extend(other.notes);
        self.crashes.extend(other.crashes);
        self.problems.extend(other.problems);
        self.skipped_in_tests += other.skipped_in_tests;
        self.dropped += other.dropped;
    }

    /// What one rule found, with 0 as its number.
    fn of(rule: &Rule, sources: &Sources, options: Options) -> Self {
        let mut outcome = Self::default();
        let with_tests = rule.plugin.include_tests();
        // A low limit can hide a bug too.
        let least = if options.is_strict {
            options.max_steps
        } else {
            0
        };
        let run = RuleRun::new(Options {
            with_tests,
            max_steps: rule.limits.max_steps.max(least),
            ..options
        });
        let cx = ProjectCx::new(sources, &run, rule.plugin);
        let all = cx.files();
        let (files, left_out): (Vec<FileCx>, Vec<FileCx>) =
            all.partition(|file| rule.covers(file.path()));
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
        let paths = cx.checked_paths(with_tests);
        let covers_nothing = !paths.is_empty() && !paths.iter().any(|path| rule.covers(path));
        run.note(|notes| {
            notes.covers_nothing = covers_nothing;
            notes.files_left_out = left_out.len();
        });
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
            let findings = findings.map(|finding| (0, finding));
            outcome.findings.extend(findings);
        }
        outcome
    }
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
        let covers = |path: &str| rule.covers(path);
        let mut out = Findings::new(limit, rule.plugin.include_tests(), &covers);
        let crash = catch(|| check(&mut out)).err();
        Run {
            path,
            found: out.finish(),
            crash,
        }
    }
}
