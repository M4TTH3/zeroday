//! Tries the questions of rules on their examples.

use std::collections::BTreeMap;
use std::fmt;

use rayon::prelude::*;
use zeroday_sdk::{Example, Finding, Plugin, Sources, Trust};
use zeroday_triage::{Case, Status, Triage};

use crate::check::{Files, try_rule};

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

    fn add_broken(&mut self, about: &str, what: &str) {
        self.broken += 1;
        self.notes.push(format!("broken example, {what}: {about}"));
    }

    fn add(&mut self, example: &Example, about: &str, result: Outcome) {
        let was_dismissed = result.is_dismissed;
        let (count, dismissed) = match example.is_bug {
            true => (&mut self.bugs, &mut self.bugs_dismissed),
            false => (&mut self.safe, &mut self.safe_cleared),
        };
        *count += 1;
        *dismissed += usize::from(was_dismissed);
        let answer = result.answer;
        match (example.is_bug, was_dismissed) {
            (true, true) => self
                .notes
                .push(format!("hidden bug, answer {answer:.2}: {about}")),
            (false, false) => self
                .notes
                .push(format!("not cleared, answer {answer:.2}: {about}")),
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
}

/// Why an example has no outcome.
enum Trouble {
    /// The example does not fit the rule.
    Broken(String),
    /// Nobody answered, so the others would fail too.
    NoAnswer(String),
}

/// Tries every example. Gives one card for each question, by rule and name.
///
/// # Errors
///
/// If there is no answer to a question.
pub fn try_all(
    rules: &[&dyn Plugin],
    triage: &Triage,
) -> Result<BTreeMap<(&'static str, &'static str), Card>, String> {
    let examples = rules.iter().flat_map(|&rule| {
        let examples = rule.examples().into_iter();
        let examples = examples.enumerate();
        examples.map(move |(number, example)| (rule, describe(number, &example), example))
    });
    let examples: Vec<(&dyn Plugin, String, Example)> = examples.collect();
    let results: Vec<_> = examples
        .par_iter()
        .map(|(rule, _, example)| try_one(*rule, example, triage))
        .collect();

    let mut cards: BTreeMap<_, Card> = BTreeMap::new();
    for ((rule, about, example), result) in examples.iter().zip(results) {
        let card = cards.entry((rule.id(), example.question)).or_default();
        match result {
            Ok(outcome) => card.add(example, about, outcome),
            Err(Trouble::Broken(what)) => card.add_broken(about, &what),
            Err(Trouble::NoAnswer(what)) => return Err(what),
        }
    }
    Ok(cards)
}

fn try_one(rule: &dyn Plugin, example: &Example, triage: &Triage) -> Result<Outcome, Trouble> {
    let mut files = Files::default();
    files.add(example.path, example.code);
    let ask = |sources: &Sources, findings| ask(rule, example, triage, sources, findings);
    try_rule(rule, &files, ask).unwrap_or_else(|what| Err(Trouble::Broken(what)))
}

fn ask(
    rule: &dyn Plugin,
    example: &Example,
    triage: &Triage,
    sources: &Sources,
    mut findings: Vec<Finding>,
) -> Result<Outcome, Trouble> {
    for finding in &mut findings {
        finding.keep_question(example.question);
    }
    findings.retain(|finding| !finding.questions().is_empty());
    let cases = findings.iter().map(|finding| Case {
        finding,
        limits: rule.limits(),
        // On trial nothing is dismissed, but we want to know if it would be.
        trust: Trust::Trusted,
    });
    let triaged = triage.run(sources, &cases.collect::<Vec<_>>());
    if let Some(what) = triaged.failure {
        return Err(Trouble::NoAnswer(what));
    }
    // With several findings, one that went wrong counts.
    let is_wrong = |status| (status == Status::Dismissed) == example.is_bug;
    let verdicts = triaged.verdicts.into_iter();
    let verdict = verdicts.max_by_key(|verdict| is_wrong(verdict.status));
    let verdict = verdict.ok_or_else(|| {
        Trouble::Broken(format!(
            "the rule does not ask {} about it",
            example.question
        ))
    })?;
    match verdict.answers.get(example.question) {
        Some(&answer) => Ok(Outcome {
            is_dismissed: verdict.status == Status::Dismissed,
            answer,
        }),
        None if verdict.status == Status::Untriaged => Err(Trouble::NoAnswer(
            "some questions have no answer".to_owned(),
        )),
        None => Err(Trouble::Broken("it is too long to ask about".to_owned())),
    }
}
