//! Tries the questions of rules on their examples.

use std::collections::BTreeMap;
use std::fmt;

use rayon::prelude::*;
use zeroday_sdk::{Example, Finding, Notes, Sources, Trust};
use zeroday_triage::{Cache, Case, Status, Triage};

use crate::libraries::LibraryFiles;
use crate::rule::Rule;
use crate::sample::{Files, try_rule};

const BROKEN: &str = "broken example";

/// How one question did.
#[derive(Debug, Default)]
pub struct Card {
    bugs: usize,
    bugs_dismissed: usize,
    safe: usize,
    safe_cleared: usize,
    /// What to look at, one line each.
    notes: Vec<String>,
    /// Examples the rule did not ask about, so nothing was tested.
    broken: usize,
}

impl Card {
    /// Whether the question hid a bug, or an example is wrong.
    pub fn is_bad(&self) -> bool {
        self.bugs_dismissed > 0 || self.broken > 0
    }

    /// The examples that do not fit the rule.
    pub fn broken_notes(&self) -> impl Iterator<Item = &String> {
        self.notes.iter().filter(|note| note.starts_with(BROKEN))
    }

    fn add_broken(&mut self, about: &str, what: &str) {
        self.broken += 1;
        self.notes.push(format!("{BROKEN}, {what}: {about}"));
    }

    fn add(&mut self, example: &Example, about: &str, result: Outcome) {
        let was_dismissed = result.is_dismissed;
        let (count, dismissed) = match example.is_bug {
            true => (&mut self.bugs, &mut self.bugs_dismissed),
            false => (&mut self.safe, &mut self.safe_cleared),
        };
        *count += 1;
        *dismissed += usize::from(was_dismissed);
        let answer = match result.wrong_route {
            Some(sure) => format!("the route looks wrong, answer {sure:.2}"),
            None => format!("answer {:.2}", result.answer),
        };
        let why = match result.unseen.is_empty() {
            true => String::new(),
            false => format!(", depends on {}", result.unseen.join(", ")),
        };
        match (example.is_bug, was_dismissed) {
            (true, true) => self.notes.push(format!("hidden bug, {answer}: {about}")),
            (false, false) => self
                .notes
                .push(format!("not cleared, {answer}{why}: {about}")),
            _ => {}
        }
    }
}

impl fmt::Display for Card {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Card {
            bugs,
            bugs_dismissed,
            safe,
            safe_cleared,
            ..
        } = self;
        writeln!(
            f,
            "  real bugs {bugs:4} tested {bugs_dismissed:4} dismissed"
        )?;
        writeln!(f, "  safe code {safe:4} tested {safe_cleared:4} cleared")?;
        self.notes
            .iter()
            .try_for_each(|note| writeln!(f, "  {note}"))
    }
}

/// The number of an example, from 1, and its first line.
fn describe(number: usize, example: &Example) -> String {
    let line = example.code.trim().lines().next().unwrap_or_default();
    format!("example {}, {line}", number + 1)
}

struct Outcome {
    is_dismissed: bool,
    answer: f64,
    /// How sure the model is that the route is wrong, if that is the reason.
    wrong_route: Option<f64>,
    /// The helpers that the model would have to see.
    unseen: Vec<String>,
}

/// Why an example has no outcome.
enum Trouble {
    /// The example does not fit the rule.
    Broken(String),
    /// Nobody answered, so the others would fail too.
    NoAnswer(String),
}

/// What came out of trying all examples.
pub struct Tried {
    /// One for each question, by rule and name.
    pub cards: BTreeMap<(&'static str, &'static str), Card>,
    /// Why some have no answer.
    pub failure: Option<String>,
}

/// Tries every example.
pub fn try_all(rules: &[Rule], libraries: &LibraryFiles, triage: &Triage) -> Tried {
    let examples = rules.iter().flat_map(|rule| {
        let examples = rule.examples.iter().enumerate();
        examples.map(move |(number, example)| (rule, describe(number, example), example))
    });
    let examples: Vec<(&Rule, String, &Example)> = examples.collect();
    let results: Vec<_> = examples
        .par_iter()
        .map(|(rule, _, example)| try_one(rule, libraries, example, triage))
        .collect();

    let mut tried = Tried {
        cards: BTreeMap::new(),
        failure: None,
    };
    for ((rule, about, example), result) in examples.iter().zip(results) {
        let card = tried.cards.entry((rule.id, example.question)).or_default();
        match result {
            Ok(outcome) => card.add(example, about, outcome),
            Err(Trouble::Broken(what)) => card.add_broken(about, &what),
            Err(Trouble::NoAnswer(what)) => tried.failure = Some(what),
        }
    }
    tried
}

/// The examples that the rule does not ask their question about.
pub fn broken(rule: &Rule, libraries: &LibraryFiles) -> Vec<String> {
    let nobody = Triage {
        judge: Err("nobody is asked"),
        model: "",
        cache: &Cache::none(),
    };
    let examples = rule.examples.iter().enumerate();
    let broken =
        examples.filter_map(
            |(number, example)| match try_one(rule, libraries, example, &nobody) {
                Err(Trouble::Broken(what)) => {
                    Some(format!("{what}: {}", describe(number, example)))
                }
                _ => None,
            },
        );
    broken.collect()
}

fn try_one(
    rule: &Rule,
    libraries: &LibraryFiles,
    example: &Example,
    triage: &Triage,
) -> Result<Outcome, Trouble> {
    let mut files = Files::default();
    files.add(example.path, example.code);
    let mut rule = Rule::read(rule.plugin).map_err(|what| Trouble::Broken(what.to_string()))?;
    rule.is_everywhere = true;
    let ask = |rule: &Rule, sources: &Sources, findings, _: &Notes| {
        ask(rule, example, triage, sources, findings)
    };
    try_rule(rule, libraries, &files, ask).unwrap_or_else(|what| Err(Trouble::Broken(what)))
}

fn ask(
    rule: &Rule,
    example: &Example,
    triage: &Triage,
    sources: &Sources,
    mut findings: Vec<Finding>,
) -> Result<Outcome, Trouble> {
    for finding in &mut findings {
        finding.keep_question(example.question);
    }
    findings.retain(|finding| !finding.questions().is_empty());
    if findings.iter().any(Finding::is_long) {
        return Err(Trouble::Broken("its route has too many steps".to_owned()));
    }
    let cases = findings.iter().map(|finding| Case {
        finding,
        limits: rule.limits,
        // On trial nothing is dismissed, but we want to know if it would be.
        trust: Trust::Trusted,
        is_example: true,
    });
    let triaged = triage.run(sources, &cases.collect::<Vec<_>>());
    if !triaged.too_long.is_empty() {
        let what = "there is too much code to ask about it";
        return Err(Trouble::Broken(what.to_owned()));
    }
    if let Some(what) = triaged.failure {
        return Err(Trouble::NoAnswer(what));
    }
    // With several findings, one that went wrong counts.
    // Nobody looks at what is unlikely either.
    let is_hidden = |status| matches!(status, Status::Dismissed | Status::Unlikely);
    let is_wrong = |status| is_hidden(status) == example.is_bug;
    let verdicts = triaged.verdicts.into_iter();
    let verdict = verdicts.max_by_key(|verdict| is_wrong(verdict.status));
    let verdict = verdict.ok_or_else(|| {
        Trouble::Broken(format!(
            "the rule does not ask {} about it",
            example.question
        ))
    })?;
    let answer = verdict.answers.get(example.question);
    let missing = || Trouble::NoAnswer("some questions have no answer".to_owned());
    let unseen = verdict
        .helpers
        .into_iter()
        .filter(|one| one.missing.is_some());
    Ok(Outcome {
        is_dismissed: is_hidden(verdict.status),
        answer: *answer.ok_or_else(missing)?,
        wrong_route: verdict
            .wrong_route
            .filter(|_| verdict.status == Status::Unlikely),
        unseen: unseen.map(|one| one.name).collect(),
    })
}
