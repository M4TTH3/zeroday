//! Leads one finding from its code to a verdict, in a few rounds.

use zeroday_ast::{Place, Project};
use zeroday_sdk::{Opened, Question, Sources, Trust};

use crate::evidence::{Evidence, MAX_NAME, evidence};
use crate::helpers::{Helper, MAX_HELPERS, helpers};
use crate::verdict::{keep_strictest, status};
use crate::{Answers, Case, HelperInfo, Missing, Request, Status, Verdict};

/// How often we ask about one finding. So helpers can have helpers, and those too.
const MAX_ROUNDS: usize = 4;

/// A finding that the model is asked about, until it has seen all that matters.
pub struct Reading<'a> {
    case: Case<'a>,
    evidence: Evidence,
    /// The helpers in the code that was added last. We ask about these now.
    helpers: Vec<Helper>,
    /// The strictest answer to each question of the rule.
    answers: Answers,
    /// The helpers that matter, from all rounds.
    found: Vec<HelperInfo>,
    /// The code of those, also if the model cannot see it, and all constants that are shown.
    code: Vec<Place>,
    round: usize,
}

/// What to do after an answer.
pub enum Next<'a> {
    /// Ask again, with more code.
    Ask(Reading<'a>),
    Done(Verdict),
}

impl<'a> Reading<'a> {
    /// Collects the code. `opened` is the file of the finding. Gives `None` if it is too
    /// much to judge well.
    pub fn start(sources: &Sources, case: Case<'a>, opened: &Opened) -> Option<Self> {
        let evidence = evidence(sources, case.finding, opened)?;
        Some(Reading {
            case,
            helpers: helpers(sources.project(), &evidence, 0, case.is_example),
            code: evidence.shown[evidence.route..].to_vec(),
            evidence,
            answers: Answers::new(),
            found: Vec::new(),
            round: 1,
        })
    }

    /// What to ask now.
    pub fn request(&self, model: &str) -> Request {
        let own = |q: &Question| (q.name().to_owned(), q.text().to_owned());
        let own = self.case.finding.questions().iter().map(own);
        let questions = own.chain(questions_about(&self.helpers));
        Request::new(model, self.evidence.clone(), questions)
    }

    /// Reads the answers to the request, or `None` if there are none.
    pub fn after(mut self, answers: Option<Answers>, sources: &Sources) -> Next<'a> {
        let project = sources.project();
        let Some(answers) = answers else {
            // Nobody knows which of them matter.
            let all = self.helpers.iter().flat_map(|one| one.all_code(project));
            self.code.extend(all);
            return self.done(false);
        };
        let before = self.evidence.shown.len();
        for (number, helper) in std::mem::take(&mut self.helpers).into_iter().enumerate() {
            let answer =
                question_name(number, &helper).and_then(|name| answers.get(&name).copied());
            if answer.is_some_and(|sure| !matters(sure, &helper)) {
                continue;
            }
            // If only some of it is there, the model gets that. It can already be wrong.
            let is_shown = answer.is_some()
                && self.round < MAX_ROUNDS
                && self.evidence.add(sources, &helper.whole_code(project));
            let missing = helper.missing.or((!is_shown).then_some(Missing::TooMuch));
            if missing.is_some() {
                self.code.extend(helper.all_code(project));
            }
            self.found.push(info(&helper, answer, missing, project));
        }
        self.code.extend(&self.evidence.shown[before..]);
        keep_strictest(self.case.finding.questions(), &mut self.answers, &answers);
        let is_all_there = self.found.iter().all(|one| one.missing.is_none());
        // It also goes on if some code is missing, to find out what else matters. Then we know if
        // a change makes the finding worse.
        if self.evidence.shown.len() == before {
            return self.done(is_all_there);
        }
        self.evidence.nearby.clear();
        self.helpers = helpers(project, &self.evidence, before, self.case.is_example);
        self.round += 1;
        Next::Ask(self)
    }

    /// `is_all_there` is false if an answer or the code of a helper is missing.
    fn done(self, is_all_there: bool) -> Next<'a> {
        let finding = self.case.finding;
        // It cannot dismiss what it did not see.
        let trust = match finding.has_others() {
            true => Trust::Trial,
            false => self.case.trust,
        };
        let mut status = status(finding.questions(), &self.answers, self.case.limits, trust);
        if !is_all_there && status != Status::Open {
            status = Status::Untriaged;
        }
        Next::Done(Verdict {
            status,
            answers: self.answers,
            helpers: self.found,
            code: self.code,
        })
    }
}

/// Asks about each helper whether the reported code depends on it. With the name of each
/// question.
fn questions_about(helpers: &[Helper]) -> impl Iterator<Item = (String, String)> {
    helpers
        .iter()
        .enumerate()
        .filter_map(move |(number, helper)| {
            let kind = if helper.is_type { "the type " } else { "" };
            let text = format!(
                "Does {kind}`{}` check, clean, limit or change a value that is used in \
                 `matched`, or check if somebody is allowed to do what `matched` does?",
                helper.name
            );
            Some((question_name(number, helper)?, text))
        })
}

/// The name of the question about a helper, or `None` if we do not ask. The question of a
/// rule cannot have such a name.
fn question_name(number: usize, helper: &Helper) -> Option<String> {
    let is_asked = number < MAX_HELPERS && helper.name.len() <= MAX_NAME;
    is_asked.then(|| format!("reads_{}", number + 1))
}

/// Whether the safety of the code depends on a helper. For a function, only a sure no is a
/// no, because one that we miss can hide a bug. For a type that has nothing to do with it,
/// the model often gives 0.3 to 0.5.
fn matters(sure: f64, helper: &Helper) -> bool {
    match helper.is_type {
        true => sure >= 0.5,
        false => sure > 0.3,
    }
}

fn info(
    helper: &Helper,
    matters: Option<f64>,
    missing: Option<Missing>,
    project: &Project,
) -> HelperInfo {
    let only = match helper.code[..] {
        [place] if helper.missing.is_none() => Some(place),
        _ => None,
    };
    let place = only.map(|place| {
        let file = project.file(place.file);
        let start = file.tree.node(place.node).span.start;
        (file.path.clone(), file.tree.line(start))
    });
    let (path, line) = place.unzip();
    HelperInfo {
        name: helper.name.clone(),
        path,
        line,
        matters,
        missing,
    }
}
