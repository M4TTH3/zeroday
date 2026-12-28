//! Reads the project and runs the rules on it.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use rayon::prelude::*;
use serde::Serialize;
use zeroday_ast::{Project, Tree};
use zeroday_sdk::{Limits, Plugin, Sources, Texts, Trust};
use zeroday_triage::{Case, Status, Triage, Triaged};

use crate::issue::{Issue, give_ids};
use crate::{engine, files, packages};

/// Where the files come from.
pub trait Source: Sync {
    /// The path of every file, sorted.
    fn paths(&self) -> &[String];

    /// Reads a file. Gives `None` if it was deleted.
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String>;
}

/// Everything one scan found.
pub struct Report {
    pub files_scanned: usize,
    pub issues: Vec<Issue>,
    pub problems: Vec<Problem>,
    /// Findings that were left out because they are in test code.
    pub skipped_in_tests: usize,
    /// Findings that were left out because a rule found too much.
    pub dropped: usize,
    pub questions: Questions,
    pub rules: Vec<RuleInfo>,
    /// Whether a rule crashed. The results are then not complete.
    pub rule_crashed: bool,
}

/// How many questions this scan had. Equal ones count once.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Questions {
    /// Sent to the AI model.
    pub asked: usize,
    /// Answered from the cache.
    pub saved: usize,
    /// Why some have no answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// The settings of one rule.
#[derive(Debug, Serialize)]
pub struct RuleInfo {
    id: &'static str,
    /// Only for rules that ask questions.
    #[serde(flatten)]
    triage: Option<RuleTriage>,
}

#[derive(Debug, Serialize)]
struct RuleTriage {
    trust: &'static str,
    dismiss_at: f64,
    report_at: f64,
    /// How many examples of real bugs the rule has.
    bugs_tested: usize,
}

impl RuleInfo {
    fn of(rule: &dyn Plugin, asked: bool) -> Self {
        let examples = rule.examples();
        let triage = || {
            let Limits { dismiss, report } = rule.limits();
            RuleTriage {
                trust: match rule.trust() {
                    Trust::Trial => "trial",
                    Trust::Trusted => "trusted",
                },
                dismiss_at: dismiss,
                report_at: report,
                bugs_tested: examples.iter().filter(|e| e.is_bug).count(),
            }
        };
        RuleInfo {
            id: rule.id(),
            triage: (asked || !examples.is_empty()).then(triage),
        }
    }
}

/// Something that was not fully checked.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Problem {
    pub path: String,
    pub what: String,
}

impl Report {
    /// How many issues have each status.
    pub fn counts(&self) -> BTreeMap<Status, usize> {
        let mut counts = BTreeMap::from(Status::ALL.map(|status| (status, 0)));
        for issue in &self.issues {
            *counts.entry(issue.status).or_default() += 1;
        }
        counts
    }
}

/// How to scan.
#[derive(Default)]
pub struct Options<'a> {
    /// Without this, findings with questions are `untriaged`.
    pub triage: Option<Triage<'a>>,
    /// Lets the AI model dismiss findings of every rule, also those on trial.
    pub trust_all: bool,
}

/// Runs every rule.
pub fn scan(source: &dyn Source, rules: &[&dyn Plugin], options: &Options) -> Result<Report> {
    let (rust, other): (Vec<&String>, _) = source.paths().iter().partition(|p| files::is_rust(p));
    let results = read_rust(source, rust);
    let mut problems = Vec::new();
    let mut trees = Vec::new();
    for (path, result) in results {
        match result {
            Ok(tree) => {
                let unread = engine::describe_unread(&tree, tree.unread()).into_iter();
                problems.extend(unread.map(|what| Problem {
                    path: path.clone(),
                    what,
                }));
                trees.push((path, tree));
            }
            Err(what) => problems.push(Problem { path, what }),
        }
    }
    let files_scanned = trees.len();
    if files_scanned == 0 {
        bail!("{}", nothing_to_scan(&problems));
    }

    let texts = PlainTexts {
        source,
        problems: Mutex::default(),
    };
    let packages = packages::find(other.into_iter(), |path| texts.read(path));
    problems.extend(packages.problems);
    let project = Project::new(trees, packages.packages);
    for (_, file) in project.files() {
        let unread = engine::describe_unread(&file.tree, &file.unread).into_iter();
        problems.extend(unread.map(|what| Problem {
            path: file.path.clone(),
            what,
        }));
    }
    let sources = Sources::new(&project, &texts);
    let outcome = engine::run_rules(rules, &sources);

    let mut untrusted = BTreeSet::new();
    let tested: Vec<HashSet<&str>> = rules.iter().map(|rule| tested_questions(*rule)).collect();
    let cases = outcome.findings.iter().map(|(number, finding)| {
        let rule = rules[*number];
        let mut questions = finding.questions().iter();
        let untested = questions.find(|q| !tested[*number].contains(q.name()));
        let trust = match (options.trust_all, untested) {
            (true, _) => Trust::Trusted,
            (false, None) => rule.trust(),
            (false, Some(question)) => {
                if rule.trust() == Trust::Trusted {
                    untrusted.insert((rule.id(), question.name()));
                }
                Trust::Trial
            }
        };
        Case {
            finding,
            limits: rule.limits(),
            trust,
        }
    });
    let cases: Vec<Case> = cases.collect();
    problems.extend(untrusted.into_iter().map(|(rule, question)| Problem {
        path: ".".to_owned(),
        what: format!(
            "rule {rule} may not dismiss anything, because no example of a real bug tests its \
             question {question}"
        ),
    }));
    let triaged = match &options.triage {
        Some(triage) => triage.run(&sources, &cases),
        None => Triaged::without_asking(&cases),
    };
    let with_questions = cases.iter().zip(&outcome.findings);
    let with_questions: HashSet<usize> = with_questions
        .filter(|(case, _)| !case.finding.questions().is_empty())
        .map(|(_, (rule, _))| *rule)
        .collect();
    let infos = rules.iter().enumerate();
    let infos = infos.map(|(number, rule)| RuleInfo::of(*rule, with_questions.contains(&number)));
    let infos = infos.collect();

    problems.extend(texts.problems.into_inner().unwrap_or_default());
    let rule_crashed = !outcome.crashes.is_empty();
    problems.extend(outcome.problems);
    problems.extend(outcome.crashes);
    problems.sort();
    Ok(Report {
        files_scanned,
        issues: give_ids(rules, outcome.findings, triaged.verdicts),
        problems,
        skipped_in_tests: outcome.skipped_in_tests,
        dropped: outcome.dropped,
        questions: Questions {
            asked: triaged.asked,
            saved: triaged.from_cache,
            failure: triaged.failure,
        },
        rules: infos,
        rule_crashed,
    })
}

/// The questions that were tried on a real bug. The others could hide one, so
/// they cannot dismiss anything.
fn tested_questions(rule: &dyn Plugin) -> HashSet<&'static str> {
    let examples = rule.examples().into_iter();
    let bugs = examples.filter(|example| example.is_bug);
    bugs.map(|example| example.question).collect()
}

fn nothing_to_scan(problems: &[Problem]) -> String {
    let mut text = "there are no Rust files to scan".to_owned();
    for problem in problems.iter().take(5) {
        let line = format!("{} {}", problem.path, problem.what);
        text += &format!("\n  {}", files::one_line(&line));
    }
    text
}

/// Reads and parses files. Leaves out those that were deleted.
fn read_rust(source: &dyn Source, paths: Vec<&String>) -> Vec<(String, Result<Tree, String>)> {
    /// Parsing takes about 90 times the size of a file in memory, so big files
    /// are parsed one after another.
    const BIG: usize = 512 * 1024;

    let read = |path: &String| {
        let text = source
            .read(path)
            .transpose()?
            .and_then(|bytes| String::from_utf8(bytes).map_err(|_| "is not valid text".to_owned()));
        Some((path.clone(), text))
    };
    let texts: Vec<_> = paths.into_par_iter().filter_map(read).collect();
    let is_big = |text: &Result<String, String>| text.as_ref().is_ok_and(|text| text.len() > BIG);
    let (big, small): (Vec<_>, Vec<_>) = texts.into_iter().partition(|(_, text)| is_big(text));

    let clock = Clock::default();
    let parse = |(path, text): (String, Result<String, String>)| {
        let tree = text.and_then(|text| {
            let limit = clock.limit();
            let start = Instant::now();
            let tree = engine::catch(|| zeroday_rust::read_with_limit(text, limit));
            clock.add(start.elapsed());
            tree.map_err(|what| format!("could not be read, which is a bug in zeroday: {what}"))
        });
        (path, tree)
    };
    let (mut trees, more): (Vec<_>, Vec<_>) = rayon::join(
        || big.into_iter().map(parse).collect(),
        || small.into_par_iter().map(parse).collect(),
    );
    trees.extend(more);
    trees.sort_by(|a, b| a.0.cmp(&b.0));
    trees
}

/// Keeps many slow files from taking forever.
#[derive(Default)]
struct Clock {
    /// How long slow files took together, in milliseconds.
    slow: AtomicU64,
}

impl Clock {
    /// How long the next file may take. Real files need less than a second.
    fn limit(&self) -> Duration {
        const MAX_SLOW: u64 = 60_000;

        match self.slow.load(Ordering::Relaxed) < MAX_SLOW {
            true => Duration::from_secs(10),
            false => Duration::from_secs(1),
        }
    }

    fn add(&self, time: Duration) {
        if time > Duration::from_secs(1) {
            self.slow
                .fetch_add(time.as_millis() as u64, Ordering::Relaxed);
        }
    }
}

/// Reads files when a rule asks for their text.
struct PlainTexts<'a> {
    source: &'a dyn Source,
    problems: Mutex<BTreeSet<Problem>>,
}

impl Texts for PlainTexts<'_> {
    fn paths(&self) -> &[String] {
        self.source.paths()
    }

    fn read(&self, path: &str) -> Option<String> {
        match self.source.read(path) {
            // A file with a few odd bytes is still searched.
            Ok(bytes) => Some(String::from_utf8_lossy(&bytes?).into_owned()),
            Err(what) => {
                let path = path.to_owned();
                let mut problems = self.problems.lock().ok()?;
                problems.insert(Problem { path, what });
                None
            }
        }
    }
}
