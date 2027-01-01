//! Runs the rules on a project and decides about what they find.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use anyhow::{Result, bail};
use serde::Serialize;
use zeroday_scip::Index;
use zeroday_sdk::{Finding, Notes, Sources, Trust};
use zeroday_triage::{Case, Cost, Status, Triage, Triaged};

use crate::engine::{self, Outcome};
use crate::group::Group;
use crate::ignore;
use crate::index::Used;
use crate::issue::{Issue, Opinion, give_ids, issues};
use crate::libraries::{self, LibraryFiles, LibraryInfo};
use crate::load::{Loaded, PlainTexts, load};
use crate::problem::{Problem, list, one_line, unread_parts};
use crate::rule::Rule;
use crate::same::put_together;
use crate::seen::{Seen, add_helpers, seen};
use crate::source::Source;

/// Everything one scan found.
pub struct Report {
    pub files_scanned: usize,
    /// What the index was good for, if there is one.
    pub index: Option<Used>,
    pub lines_scanned: usize,
    /// Whether settings that can hide a bug were ignored.
    pub strict: bool,
    pub issues: Vec<Issue>,
    /// Places that many of the issues share. Empty until the status of each issue is
    /// clear, which a comparison can change.
    pub groups: Vec<Group>,
    pub problems: Vec<Problem>,
    /// Those of the problems that are about how a rule is written, and not about code that
    /// nobody checked.
    pub hints: Vec<Problem>,
    /// Findings that were left out because they are in test code.
    pub skipped_in_tests: usize,
    /// Findings that were left out because a rule found too much.
    pub dropped: usize,
    pub questions: Questions,
    pub rules: Vec<RuleInfo>,
    /// The library files of the user.
    pub libraries: Vec<LibraryInfo>,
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
    /// What the answers of the model took.
    #[serde(flatten)]
    pub cost: Cost,
    /// Why some have no answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// The settings of one rule.
#[derive(Debug, Serialize)]
pub struct RuleInfo {
    id: &'static str,
    /// How long it worked, with the files that it looked at side by side one after another.
    seconds: f64,
    /// With more steps, an issue is `unlikely`. Only for rules that follow data.
    #[serde(skip_serializing_if = "Option::is_none")]
    max_steps: Option<usize>,
    /// Only for rules that ask questions.
    #[serde(flatten)]
    triage: Option<RuleTriage>,
    /// Its dataflow settings that can hide a bug.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    settings: BTreeSet<String>,
    /// How many files it may not report anything in.
    #[serde(skip_serializing_if = "is_zero")]
    files_left_out: usize,
}

#[derive(Debug, Serialize)]
struct RuleTriage {
    trust: &'static str,
    dismiss_at: f64,
    report_at: f64,
    unlikely_at: f64,
    max_functions: usize,
    max_characters: usize,
    /// How many examples of real bugs the rule has.
    bugs_tested: usize,
    /// Questions that no example of a real bug tests. They cannot dismiss.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    untested_questions: BTreeSet<&'static str>,
}

impl RuleInfo {
    /// `found` has the findings of this rule.
    fn of<'f>(
        rule: &Rule,
        notes: &Notes,
        time: Duration,
        found: impl Iterator<Item = &'f Finding>,
    ) -> Self {
        let asked: Vec<_> = found.filter(|f| !f.questions().is_empty()).collect();
        let triage = || RuleTriage {
            trust: match rule.trust {
                Trust::Trial => "trial",
                Trust::Trusted => "trusted",
            },
            dismiss_at: rule.limits.dismiss_at,
            report_at: rule.limits.report_at,
            unlikely_at: rule.limits.unlikely_at,
            max_functions: rule.limits.max_functions,
            max_characters: rule.limits.max_characters,
            bugs_tested: rule.bugs().count(),
            untested_questions: asked.iter().flat_map(|f| rule.untested(f)).collect(),
        };
        RuleInfo {
            id: rule.id,
            seconds: time.as_millis() as f64 / 1_000.0,
            max_steps: notes.follows_data.then_some(rule.limits.max_steps),
            triage: (!asked.is_empty() || !rule.examples.is_empty()).then(triage),
            settings: notes.settings.clone(),
            files_left_out: notes.files_left_out,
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
pub struct Options<'a> {
    /// Without this, findings with questions are `untriaged`, or `unlikely` if the route is
    /// too long.
    pub triage: Option<Triage<'a>>,
    /// Knows what methods are, also where nobody wrote down the type.
    /// There can be one for each set of features.
    pub indexes: &'a [Index],
    /// What is known about libraries.
    pub libraries: &'a LibraryFiles,
    /// Lets the AI model dismiss findings of every rule, also those on trial.
    pub trust_all: bool,
    /// Ignores settings of rules and library files that can hide a bug.
    pub strict: bool,
    /// Lets comments in the code ignore an issue.
    pub with_comments: bool,
    /// Rules that do not run this time. A comment for one of them is no problem.
    pub left_out: &'a [&'static str],
}

fn is_zero(number: &usize) -> bool {
    *number == 0
}

/// Runs every rule.
pub fn scan(
    source: &dyn Source,
    rules: &[Rule],
    options: &Options,
    every_way: bool,
) -> Result<Report> {
    let version = Version::read(source, options.indexes, options.libraries)?;
    Ok(version.find(rules, options, every_way).judge())
}

/// The code of a project at one time, ready for the rules.
pub struct Version<'s> {
    texts: PlainTexts<'s>,
    loaded: Loaded,
}

impl<'s> Version<'s> {
    /// Fails if there is nothing to scan.
    pub fn read(
        source: &'s dyn Source,
        indexes: &[Index],
        libraries: &LibraryFiles,
    ) -> Result<Self> {
        let texts = PlainTexts::new(source);
        let mut loaded = load(&texts, None, indexes, libraries);
        if loaded.project.files().next().is_none() {
            bail!("{}", nothing_to_scan(&loaded.problems));
        }
        let files = loaded.project.files();
        let unread = files.flat_map(|(_, file)| unread_parts(file));
        loaded.problems.extend(unread);
        Ok(Version { texts, loaded })
    }

    /// Runs every rule. If thousands of ways lead to the same places, this only gives
    /// the shortest without `every_way`.
    pub fn find<'a>(
        &'a self,
        rules: &'a [Rule<'a>],
        options: &'a Options<'a>,
        every_way: bool,
    ) -> Found<'a, 's> {
        let sources = Sources::new(&self.loaded.project, &self.texts);
        let flow = zeroday_sdk::Options {
            is_strict: options.strict,
            every_way,
            ..Default::default()
        };
        let mut outcome = engine::run_rules(rules, &sources, flow);
        // A comment is about one line, so there each place counts by itself.
        let except = ignore::START;
        outcome.findings = put_together(&self.loaded.project, outcome.findings, except);
        Found {
            texts: &self.texts,
            loaded: &self.loaded,
            sources,
            rules,
            options,
            ids: give_ids(rules, &mut outcome.findings),
            outcome,
        }
    }
}

/// What the rules found, before anybody decided about it.
pub struct Found<'a, 's> {
    texts: &'a PlainTexts<'s>,
    loaded: &'a Loaded,
    sources: Sources<'a>,
    rules: &'a [Rule<'a>],
    options: &'a Options<'a>,
    outcome: Outcome,
    /// One for each finding.
    ids: Vec<String>,
}

impl Found<'_, '_> {
    /// The code behind each finding, by its ID.
    fn seen(&self) -> HashMap<String, Seen> {
        let seen = seen(&self.sources, &self.outcome.findings);
        self.ids.iter().cloned().zip(seen).collect()
    }

    /// Whether there are thousands of ways, so that not all are shown.
    pub fn has_extra(&self) -> bool {
        let mut findings = self.outcome.findings.iter();
        findings.any(|(_, finding)| finding.is_extra())
    }

    /// If there are thousands of ways, forgets the longest. It keeps those that are not
    /// in all of the older versions, or that led through other code there. A version is
    /// `None` if it had no code.
    pub fn keep_shown(&mut self, older: &[Option<&Found>]) {
        if self.has_extra() {
            let older: Vec<HashMap<String, Seen>> = older
                .iter()
                .map(|found| found.map(Found::seen).unwrap_or_default())
                .collect();
            let now = self.seen();
            let is_old = |id: &str| older.iter().all(|older| older.get(id) == now.get(id));
            self.keep(|id, finding| !finding.is_extra() || !is_old(id));
        }
    }

    /// Whether there is nothing to say about any code.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty() && self.outcome.dropped == 0
    }

    /// Forgets findings, by their ID. Nobody asks the AI model about them.
    pub fn keep(&mut self, is_wanted: impl Fn(&str, &Finding) -> bool) {
        let findings = std::mem::take(&mut self.outcome.findings).into_iter();
        let all = findings.zip(std::mem::take(&mut self.ids));
        let kept = all.filter(|((_, finding), id)| is_wanted(id, finding));
        (self.outcome.findings, self.ids) = kept.unzip();
    }

    /// Decides about each finding.
    pub fn judge(self) -> Report {
        let Found {
            texts,
            loaded,
            sources,
            rules,
            options,
            outcome,
            ids,
        } = self;
        let Loaded {
            project,
            problems,
            index,
        } = loaded;
        let mut problems = problems.clone();
        let lines = project.files().map(|(_, file)| file.tree.source().lines());
        let findings = &outcome.findings;
        let cases = findings.iter();
        let cases = cases.map(|(number, finding)| rules[*number].case(finding, options.trust_all));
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
                outcome.times[number],
                own.map(|(_, finding)| finding),
            )
        });
        let infos: Vec<RuleInfo> = infos.collect();
        let comments = match options.with_comments {
            true => {
                let found = ignore::find(rules, options.left_out, findings, &sources);
                problems.extend(found.problems);
                found.reasons
            }
            false => vec![None; findings.len()],
        };

        let mut seen = seen(&sources, findings);
        add_helpers(&sources, &mut seen, &triaged.verdicts);
        let opinions = triaged.verdicts.into_iter().zip(comments).zip(seen);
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
        problems.extend(without_evidence(triaged.without_evidence));
        problems.extend(rule_problems(rules, &outcome.notes));
        let mut hints = hints(rules, &outcome.notes);
        hints.extend(libraries::mistakes(project));
        problems.extend(hints.iter().cloned());
        let rule_crashed = !outcome.crashes.is_empty();
        problems.extend(outcome.problems);
        problems.extend(outcome.crashes);
        problems.sort();
        let issues = issues(rules, outcome.findings, ids, opinions);
        Report {
            files_scanned: project.files().count(),
            index: *index,
            lines_scanned: lines.map(Iterator::count).sum(),
            strict: options.strict,
            groups: Vec::new(),
            issues,
            problems,
            hints,
            skipped_in_tests: outcome.skipped_in_tests,
            dropped: outcome.dropped,
            questions: Questions {
                asked: triaged.asked,
                saved: triaged.from_cache,
                cost: triaged.cost,
                failure: triaged.failure,
            },
            rules: infos,
            libraries: options.libraries.infos(),
            rule_crashed,
            new_since: None,
        }
    }
}

/// Settings that could mean one of the project's own functions, but do not.
pub fn hints(rules: &[Rule], notes: &[Notes]) -> Vec<Problem> {
    let all = rules.iter().zip(notes).flat_map(|(rule, notes)| {
        let at_a_call = notes.not_trusted.iter();
        let at_a_call = at_a_call.map(|((setting, value), (path, line))| {
            format!(
                "{setting}({value:?}) in rule {} does not count in {path} line {line}, because \
                 that can be your own method. Start with crate:: if you mean that one",
                rule.id
            )
        });
        let names = notes.short_names.iter();
        let names = names.filter(|&name| !notes.not_trusted.contains_key(name));
        let others = names.map(|(setting, value)| {
            format!(
                "{setting}({value:?}) in rule {} does not trust your own function with that \
                 name. Start with crate:: if you mean that one, or with the name of a library",
                rule.id
            )
        });
        at_a_call.chain(others).map(Problem::anywhere)
    });
    all.collect()
}

/// How the settings start that get code instead of a name.
const FOUND_BY_THE_RULE: &[&str] = &["any_of in ", "inputs_of in ", "value_of in "];

/// What the rules could not do.
pub fn rule_problems(rules: &[Rule], notes: &[Notes]) -> Vec<Problem> {
    let mut problems = Vec::new();
    for (rule, notes) in rules.iter().zip(notes) {
        for (setting, value) in &notes.unused {
            let id = rule.id;
            // The rule looked for this code by itself, as in `any_of(cx.calls("parse"))`.
            let is_found = FOUND_BY_THE_RULE
                .iter()
                .any(|start| value.starts_with(start));
            problems.push(Problem::anywhere(match is_found {
                true => format!("{setting}({value:?}) in rule {id} got no code it could check"),
                false => format!(
                    "{setting}({value:?}) in rule {id} matches nothing it could check. Is it a typo?"
                ),
            }));
        }
        for (setting, value, place) in &notes.no_checks {
            let id = rule.id;
            problems.push(Problem::anywhere(format!(
                "{setting}({value:?}) in rule {id} also got the code at {place}, which makes \
                 nothing safe. It can be a call, a macro, `a == b` or `a != b`. For something \
                 like `count > 0`, use cleaned_by with the value_of each `count` that is fine, \
                 which `count.comparisons()` can tell"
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
        if !notes.missed_calls.is_empty() {
            let id = rule.id;
            let names = list(notes.missed_calls.iter().cloned().collect());
            problems.push(Problem::anywhere(format!(
                "rule {id} could not find every call of functions with these names, because too \
                 many share them: {names}"
            )));
        }
        if notes.ways_left_out > 0 {
            let (id, count) = (rule.id, notes.ways_left_out);
            problems.push(Problem::anywhere(format!(
                "rule {id} found {count} more ways between the same places, and only got the \
                 shortest"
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
    let names = notes.iter().flat_map(|notes| &notes.unclear_macros);
    let names: BTreeSet<&String> = names.collect();
    if !names.is_empty() {
        let names = list(names.into_iter().cloned().collect());
        problems.push(Problem::anywhere(format!(
            "rules can miss functions and types from these macros, because it is not clear which \
             names they get: {names}"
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
            "has too much code to follow all data through {}, so issues can be missing, and others can come from a guess about what it does",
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

fn without_evidence(count: usize) -> Option<Problem> {
    let what = "issues have no evidence in their file, because there would be too much in all";
    (count > 0).then(|| Problem::anywhere(format!("{count} {what}")))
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
