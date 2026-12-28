//! Runs the rules on a project and decides about what they find.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use serde::{Serialize, Serializer};
use zeroday_scip::Index;
use zeroday_sdk::{Finding, Notes, Sources, Trust};
use zeroday_triage::{Case, Status, Triage, Triaged};

use crate::group::{Group, groups};
use crate::index::Used;
use crate::issue::{Issue, Opinion, give_ids};
use crate::load::{Loaded, PlainTexts, load};
use crate::problem::{Problem, list, one_line, unread_parts};
use crate::rule::Rule;
use crate::seen::seen;
use crate::source::Source;
use crate::{engine, ignore};

/// Everything one scan found.
pub struct Report {
    pub files_scanned: usize,
    /// What the index was good for, if there is one.
    pub index: Option<Used>,
    pub lines_scanned: usize,
    /// Whether settings that can hide a bug were ignored.
    pub strict: bool,
    pub issues: Vec<Issue>,
    /// Places that many of the issues share.
    pub groups: Vec<Group>,
    pub problems: Vec<Problem>,
    /// Findings that were left out because they are in test code.
    pub skipped_in_tests: usize,
    /// Findings that were left out because a rule found too much.
    pub dropped: usize,
    pub questions: Questions,
    pub rules: Vec<RuleInfo>,
    /// Whether a rule crashed. The results are then not complete.
    pub rule_crashed: bool,
    /// What is new, if this was compared with an earlier commit.
    pub new_since: Option<NewSince>,
}

/// What is new since an earlier commit.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NewSince {
    pub commit: String,
    /// How many of the issues that somebody has to look at are new.
    pub issues: usize,
    /// How many more were dropped than in that commit.
    pub dropped: usize,
}

/// How many questions this scan had. Equal ones count once.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Questions {
    /// Sent to the AI model.
    pub asked: usize,
    /// Answered from the cache, which is free.
    pub saved: usize,
    /// How much text the model read and wrote.
    pub tokens: u64,
    /// What that cost.
    #[serde(serialize_with = "rounded")]
    pub dollars: f64,
    /// Why some have no answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// The sum can differ in the last digits, because answers come back in any order.
fn rounded<S: Serializer>(dollars: &f64, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_f64((dollars * 1e6).round() / 1e6)
}

/// The settings of one rule.
#[derive(Debug, Serialize)]
pub struct RuleInfo {
    id: &'static str,
    /// Only for rules that ask questions.
    #[serde(flatten)]
    triage: Option<RuleTriage>,
    /// Its dataflow settings that can hide a bug.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    settings: BTreeSet<String>,
}

#[derive(Debug, Serialize)]
struct RuleTriage {
    trust: &'static str,
    dismiss_at: f64,
    report_at: f64,
    /// How many examples of real bugs the rule has.
    bugs_tested: usize,
    /// Questions that no example of a real bug tests. They cannot dismiss.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    untested_questions: BTreeSet<&'static str>,
}

impl RuleInfo {
    /// `found` has the findings of this rule.
    fn of<'f>(rule: &Rule, notes: &Notes, found: impl Iterator<Item = &'f Finding>) -> Self {
        let asked: Vec<_> = found.filter(|f| !f.questions().is_empty()).collect();
        let triage = || RuleTriage {
            trust: match rule.trust {
                Trust::Trial => "trial",
                Trust::Trusted => "trusted",
            },
            dismiss_at: rule.limits.dismiss,
            report_at: rule.limits.report,
            bugs_tested: rule.bugs().count(),
            untested_questions: asked.iter().flat_map(|f| rule.untested(f)).collect(),
        };
        RuleInfo {
            id: rule.id,
            triage: (!asked.is_empty() || !rule.examples.is_empty()).then(triage),
            settings: notes.settings.clone(),
        }
    }

    /// Says if a trusted rule has a question that may not dismiss anything.
    fn problem(&self) -> Option<Problem> {
        let triage = self.triage.as_ref()?;
        let question = triage.untested_questions.first()?;
        (triage.trust == "trusted").then(|| {
            Problem::anywhere(format!(
                "rule {} may not dismiss everything, because no example of a real bug tests its \
                 question {question}",
                self.id
            ))
        })
    }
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
    /// Knows what methods are, also where nobody wrote down the type.
    pub index: Option<&'a Index>,
    /// Lets the AI model dismiss findings of every rule, also those on trial.
    pub trust_all: bool,
    /// Ignores settings of rules that can hide a bug.
    pub strict: bool,
    /// Lets comments in the code ignore an issue.
    pub with_comments: bool,
}

/// Runs every rule.
pub fn scan(source: &dyn Source, rules: &[Rule], options: &Options) -> Result<Report> {
    let texts = PlainTexts::new(source);
    let Loaded {
        project,
        mut problems,
        index,
    } = load(&texts, None, options.index);
    let files_scanned = project.files().count();
    if files_scanned == 0 {
        bail!("{}", nothing_to_scan(&problems));
    }
    let lines = project.files().map(|(_, file)| file.tree.source().lines());
    let lines_scanned = lines.map(Iterator::count).sum();
    let unread = project.files().flat_map(|(_, file)| unread_parts(file));
    problems.extend(unread);

    let sources = Sources::new(&project, &texts);
    let outcome = engine::run_rules(rules, &sources, options.strict);
    let findings = &outcome.findings;
    let cases = findings.iter().map(|(number, finding)| Case {
        finding,
        limits: rules[*number].limits,
        trust: match options.trust_all {
            true => Trust::Trusted,
            false => rules[*number].trust_for(finding),
        },
    });
    let cases: Vec<Case> = cases.collect();
    let triaged = match &options.triage {
        Some(triage) => triage.run(&sources, &cases),
        None => Triaged::without_asking(&cases),
    };
    let infos = rules.iter().enumerate().map(|(number, rule)| {
        let own = findings.iter().filter(|(rule, _)| *rule == number);
        RuleInfo::of(
            rule,
            &outcome.notes[number],
            own.map(|(_, finding)| finding),
        )
    });
    let infos: Vec<RuleInfo> = infos.collect();
    let comments = match options.with_comments {
        true => {
            let found = ignore::find(rules, findings, &sources);
            problems.extend(found.problems);
            found.reasons
        }
        false => vec![None; findings.len()],
    };

    let opinions = triaged.verdicts.iter().cloned().zip(comments);
    let opinions = opinions.zip(seen(&sources, findings));
    let opinions = opinions.map(|((verdict, comment), seen)| Opinion {
        verdict,
        comment,
        seen,
    });
    let opinions: Vec<Opinion> = opinions.collect();

    if !options.trust_all {
        problems.extend(infos.iter().filter_map(RuleInfo::problem));
    }
    problems.extend(texts.problems());
    problems.extend(too_long(&cases, &triaged.too_long));
    problems.extend(rule_problems(rules, &outcome.notes));
    let rule_crashed = !outcome.crashes.is_empty();
    problems.extend(outcome.problems);
    problems.extend(outcome.crashes);
    problems.sort();
    let issues = give_ids(rules, outcome.findings, opinions);
    Ok(Report {
        files_scanned,
        index,
        lines_scanned,
        strict: options.strict,
        groups: groups(&issues),
        issues,
        problems,
        skipped_in_tests: outcome.skipped_in_tests,
        dropped: outcome.dropped,
        questions: Questions {
            asked: triaged.asked,
            saved: triaged.from_cache,
            tokens: triaged.cost.tokens,
            dollars: triaged.cost.dollars,
            failure: triaged.failure,
        },
        rules: infos,
        rule_crashed,
        new_since: None,
    })
}

/// What the rules could not do.
fn rule_problems(rules: &[Rule], notes: &[Notes]) -> Vec<Problem> {
    let mut problems = Vec::new();
    for (rule, notes) in rules.iter().zip(notes) {
        for (setting, value) in &notes.unused {
            let id = rule.id;
            problems.push(Problem::anywhere(format!(
                "{setting}({value:?}) in rule {id} matches nothing it could check. Is it a typo?"
            )));
        }
        // A setting in `unused` says why.
        if notes.covers_nothing && notes.unused.is_empty() {
            let id = rule.id;
            problems.push(Problem::anywhere(format!(
                "the settings of rule {id} leave out every file it could check"
            )));
        }
        if notes.has_unused_taint {
            let id = rule.id;
            problems.push(Problem::anywhere(format!(
                "with_taint changes nothing in rule {id}, because it follows no data"
            )));
        }
        if notes.is_cut {
            let id = rule.id;
            problems.push(Problem::anywhere(format!(
                "rule {id} found too many routes, so some were dropped"
            )));
        }
    }
    let names = notes.iter().flat_map(|notes| &notes.common_names);
    let names: BTreeSet<&String> = names.collect();
    if !names.is_empty() {
        let names = list(names.into_iter().cloned().collect());
        problems.push(Problem::anywhere(format!(
            "data was not followed into functions with these names, because too many share them: {names}"
        )));
    }
    // Several rules can skip the same function.
    let mut functions: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for (path, line) in notes.iter().flat_map(|notes| &notes.too_long) {
        functions.entry(path).or_default().insert(*line);
    }
    problems.extend(functions.into_iter().map(|(path, lines)| Problem {
        path: path.to_owned(),
        what: format!(
            "has too much code to follow all data through {}",
            functions_on(&lines)
        ),
    }));
    problems
}

fn functions_on(lines: &BTreeSet<usize>) -> String {
    let what = if lines.len() == 1 {
        "function"
    } else {
        "functions"
    };
    let lines = lines.iter().map(|line| format!("line {line}")).collect();
    format!("the {what} on {}", list(lines))
}

/// Says where there is too much code to ask about.
fn too_long(cases: &[Case], numbers: &[usize]) -> Vec<Problem> {
    let mut lines: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for &number in numbers {
        let finding = cases[number].finding;
        lines
            .entry(finding.path())
            .or_default()
            .insert(finding.line());
    }
    let problem = |(path, lines): (&str, BTreeSet<usize>)| Problem {
        path: path.to_owned(),
        what: format!(
            "has too much code to ask the AI model about {}",
            list(lines.iter().map(|line| format!("line {line}")).collect())
        ),
    };
    lines.into_iter().map(problem).collect()
}

fn nothing_to_scan(problems: &[Problem]) -> String {
    let mut text = "there are no Rust files to scan".to_owned();
    for problem in problems.iter().take(5) {
        let line = format!("{} {}", problem.path, problem.what);
        text += &format!("\n  {}", one_line(&line));
    }
    text
}
