use std::collections::BTreeMap;

use serde::{Serialize, Serializer};
use zeroday_ast::Place;
use zeroday_sdk::{Limits, Question, Trust};

use crate::Answers;

/// What should happen with an issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Report it.
    Open,
    /// Nobody is sure yet, so a person or an agent should look.
    NeedsReview,
    /// A false alarm.
    Dismissed,
    /// There was a question about it, but no answer, or the model could not see code that
    /// matters. Treated like `Open`.
    Untriaged,
    /// The way that the data takes is probably wrong, or it is very long. There can still be a
    /// bug, but nobody has to look at this first.
    Unlikely,
    /// Somebody wrote in the code why it is fine.
    Ignored,
}

impl Status {
    /// Every status.
    pub const ALL: [Status; 6] = [
        Status::Open,
        Status::NeedsReview,
        Status::Dismissed,
        Status::Untriaged,
        Status::Unlikely,
        Status::Ignored,
    ];

    /// Whether nobody has to look at the issue.
    pub fn is_settled(self) -> bool {
        matches!(self, Status::Dismissed | Status::Unlikely | Status::Ignored)
    }

    /// The name used in the output.
    pub fn name(self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::NeedsReview => "needs_review",
            Status::Dismissed => "dismissed",
            Status::Untriaged => "untriaged",
            Status::Unlikely => "unlikely",
            Status::Ignored => "ignored",
        }
    }
}

/// What we think of one finding.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    /// What should happen with it.
    pub status: Status,
    /// The answers that led to it.
    pub answers: Answers,
    /// How sure the model is that the data never gets to the reported code, from 0 to 1.
    pub wrong_route: Option<f64>,
    /// What may decide whether the code is safe.
    pub helpers: Vec<HelperInfo>,
    /// The code of those, also if the model did not see it, and all constants that were shown.
    pub code: Vec<Place>,
    /// What the model gets to see, if there was a question.
    pub evidence: Option<EvidenceInfo>,
}

/// What the model gets to see of one finding, so that somebody else can judge it too. It is
/// also there if nobody answered. It can end with code that the model no longer needed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EvidenceInfo {
    /// The questions of the rule, by name. Those about the route and about helpers are not
    /// in here.
    pub questions: BTreeMap<&'static str, &'static str>,
    /// Each part of the code, by name. Written as lines, which are easier to read in JSON.
    #[serde(serialize_with = "as_lines")]
    pub code: BTreeMap<&'static str, String>,
}

impl EvidenceInfo {
    /// About how much room the code takes in the results, in bytes. Each line is indented.
    pub(crate) fn size(&self) -> usize {
        let size = |text: &String| text.len() + 12 * text.lines().count();
        self.code.values().map(size).sum()
    }
}

fn as_lines<S: Serializer>(
    code: &BTreeMap<&'static str, String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
    serializer.collect_map(code.iter().map(|(name, text)| (name, lines(text))))
}

impl Verdict {
    /// For a finding that has no answers.
    pub fn without_answers(status: Status) -> Self {
        Verdict {
            status,
            answers: Answers::new(),
            wrong_route: None,
            helpers: Vec::new(),
            code: Vec::new(),
            evidence: None,
        }
    }
}

/// A function, macro or type of the project that may decide whether some code is safe.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HelperInfo {
    /// Its name in the code that uses it.
    pub name: String,
    /// The file it is in. `None` if there is more than one, or none that we can see.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Its first line there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// How sure the model is that it matters, from 0 to 1. `None` if we did not ask,
    /// because there are too many or its name is too long.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matters: Option<f64>,
    /// Why the model did not see its code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<Missing>,
}

/// Why the model did not see the code of a helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    /// We do not have it, for example because a macro makes it.
    NoCode,
    /// Too many functions have this name, and we do not know which one is meant.
    TooMany,
    /// There was no room left for it, the model already answered too often, or too many
    /// functions pass it in.
    TooMuch,
}

/// Keeps the strictest of two answers to each question. So reading more code can make a
/// finding look worse, but not better.
pub fn keep_strictest(questions: &[Question], answers: &mut Answers, new: &Answers) {
    for question in questions {
        let name = question.name();
        let Some(&yes) = new.get(name) else {
            continue;
        };
        let known = answers.entry(name.to_owned()).or_insert(yes);
        *known = match question.safe_answer() {
            true => known.min(yes),
            false => known.max(yes),
        };
    }
}

/// `1.0 - 0.7` is a tiny bit more than 0.3 on a computer.
pub const CLOSE: f64 = 1e-9;

/// Turns answers into a status.
///
/// A finding is only dismissed if every question says so. If they disagree,
/// somebody has to look.
pub fn status(questions: &[Question], answers: &Answers, limits: Limits, trust: Trust) -> Status {
    let mut sureness = Vec::new();
    for question in questions {
        let Some(&yes) = answers.get(question.name()) else {
            return Status::Untriaged;
        };
        // How sure Jev is that this is a false alarm.
        sureness.push(match question.safe_answer() {
            true => yes,
            false => 1.0 - yes,
        });
    }
    if sureness
        .iter()
        .all(|&sure| sure >= limits.dismiss_at - CLOSE)
    {
        match trust {
            Trust::Trusted => Status::Dismissed,
            Trust::Trial => Status::NeedsReview,
        }
    } else if sureness
        .iter()
        .all(|&sure| sure <= limits.report_at + CLOSE)
    {
        Status::Open
    } else {
        Status::NeedsReview
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(answers: &[(&str, f64)], trust: Trust) -> Status {
        let questions = [Question::new("a", "", true), Question::new("b", "", false)];
        let answers = answers.iter().map(|&(name, p)| (name.to_owned(), p));
        let count = answers.len();
        let limits = Limits::new();
        status(
            &questions[..count.max(1)],
            &answers.collect(),
            limits,
            trust,
        )
    }

    #[test]
    fn one_answer_is_compared_with_the_limits() {
        for (answer, expected) in [
            (1.0, Status::Dismissed),
            (0.8, Status::Dismissed),
            (0.79, Status::NeedsReview),
            (0.31, Status::NeedsReview),
            (0.3, Status::Open),
            (0.0, Status::Open),
        ] {
            assert_eq!(with(&[("a", answer)], Trust::Trusted), expected, "{answer}");
        }
    }

    /// `1.0 - 0.7` is a bit more than 0.3.
    #[test]
    fn a_no_has_the_same_limits() {
        for (answer, expected) in [
            (0.2, Status::Dismissed),
            (0.21, Status::NeedsReview),
            (0.69, Status::NeedsReview),
            (0.7, Status::Open),
        ] {
            let questions = [Question::new("b", "", false)];
            let answers = Answers::from([("b".to_owned(), answer)]);
            let status = status(&questions, &answers, Limits::new(), Trust::Trusted);
            assert_eq!(status, expected, "{answer}");
        }
    }

    /// For question b, a yes means that it is a bug.
    #[test]
    fn the_strictest_answer_is_kept() {
        let questions = [Question::new("a", "", true), Question::new("b", "", false)];
        let all = |a, b| Answers::from([("a".to_owned(), a), ("b".to_owned(), b)]);
        let mut answers = Answers::new();
        for (new, expected) in [
            (all(0.8, 0.2), all(0.8, 0.2)),
            (all(0.9, 0.1), all(0.8, 0.2)),
            (all(0.1, 0.9), all(0.1, 0.9)),
        ] {
            keep_strictest(&questions, &mut answers, &new);
            assert_eq!(answers, expected);
        }
    }

    #[test]
    fn trial_never_dismisses() {
        assert_eq!(with(&[("a", 1.0)], Trust::Trial), Status::NeedsReview);
        assert_eq!(with(&[("a", 0.0)], Trust::Trial), Status::Open);
    }

    #[test]
    fn all_answers_have_to_agree() {
        // For question b, a no means that it is safe.
        let both = |a, b| with(&[("a", a), ("b", b)], Trust::Trusted);
        assert_eq!(both(0.9, 0.1), Status::Dismissed);
        assert_eq!(both(0.9, 0.9), Status::NeedsReview);
        assert_eq!(both(0.1, 0.9), Status::Open);
        assert_eq!(both(0.9, 0.5), Status::NeedsReview);
    }

    #[test]
    fn missing_answer_is_untriaged() {
        assert_eq!(with(&[], Trust::Trusted), Status::Untriaged);
        assert_eq!(
            with(&[("a", 0.9), ("x", 0.1)], Trust::Trusted),
            Status::Untriaged
        );
    }

    #[test]
    fn names_match_the_json() {
        for status in Status::ALL {
            assert_eq!(serde_json::to_value(status).unwrap(), status.name());
        }
    }
}
