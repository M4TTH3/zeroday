//! Leads one finding from its code to a verdict, in a few rounds.

use zeroday_ast::{Place, Project};
use zeroday_sdk::{Opened, Question, Sources, Trust};

use crate::evidence::{Evidence, MAX_NAME, evidence};
use crate::helpers::{Helper, MAX_HELPERS, helpers};
use crate::verdict::{CLOSE, keep_strictest, status};
use crate::{Answers, Case, EvidenceInfo, HelperInfo, Missing, Request, Status, Verdict};

/// How often we ask about one finding. So helpers can have helpers, and those too.
const MAX_ROUNDS: usize = 4;

/// Two questions about the route, by name. If the answer to both is yes, the data never gets
/// to the reported code. One alone is wrong more often, and so is one about each step.
const ROUTE_QUESTIONS: [(&str, &str); 2] = [
    (
        "route_own",
        "Is the value that `matched` uses made by the program itself or taken from its own \
         settings, and not chosen by the person at step 1?",
    ),
    (
        "route_other",
        "Does the value that `matched` uses come from somewhere else than step 1, such as a \
         setting, a constant, a random name, a hash or another program?",
    ),
];

/// A finding that the model is asked about, until it has seen all that matters.
pub struct Reading<'a> {
    case: Case<'a>,
    evidence: Evidence,
    /// The helpers in the code that was added last. We ask about these now.
    helpers: Vec<Helper>,
    /// The strictest answer to each question of the rule.
    answers: Answers,
    /// How sure the model is that the route is wrong.
    wrong_route: Option<f64>,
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
        let evidence = evidence(sources, case.finding, opened, case.limits)?;
        Some(Reading {
            case,
            helpers: helpers(sources.project(), &evidence, 0, case.is_example),
            code: evidence.shown[evidence.route..].to_vec(),
            evidence,
            answers: Answers::new(),
            wrong_route: None,
            found: Vec::new(),
            round: 1,
        })
    }

    /// What to ask now.
    pub fn request(&self, model: &str) -> Request {
        let own = |q: &Question| (q.name().to_owned(), q.text().to_owned());
        let own = self.case.finding.questions().iter().map(own);
        let route = ROUTE_QUESTIONS.iter().filter(|_| self.asks_about_route());
        let route = route.map(|&(name, text)| (name.to_owned(), text.to_owned()));
        let questions = own.chain(route).chain(questions_about(&self.helpers));
        Request::new(model, self.evidence.clone(), questions)
    }

    /// Whether we ask if the route is right. Once is enough, because the code of helpers does
    /// not say more about it.
    fn asks_about_route(&self) -> bool {
        let finding = self.case.finding;
        self.round == 1 && finding.follows_data() && finding.steps().len() > 1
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
        if self.asks_about_route() {
            let [own, other] = ROUTE_QUESTIONS.map(|(name, _)| answers.get(name).copied());
            self.wrong_route = own.zip(other).map(|(own, other)| own.min(other));
        }
        keep_strictest(self.case.finding.questions(), &mut self.answers, &answers);
        if self.is_unlikely() {
            return self.done(true);
        }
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
        let is_all_there = self.found.iter().all(|one| one.missing.is_none());
        // More code can only make a finding look worse, so an open one stays open. Any other goes
        // on even if some code is missing, to find out what else matters. Then we know if a
        // change makes the finding worse.
        if self.evidence.shown.len() == before || self.status() == Status::Open {
            return self.done(is_all_there);
        }
        self.evidence.nearby.clear();
        self.helpers = helpers(project, &self.evidence, before, self.case.is_example);
        self.round += 1;
        Next::Ask(self)
    }

    /// Whether the model says that the route is wrong.
    fn is_unlikely(&self) -> bool {
        let limit = self.case.limits.unlikely_at - CLOSE;
        self.wrong_route.is_some_and(|sure| sure >= limit)
    }

    /// What the questions of the rule say so far.
    fn status(&self) -> Status {
        let finding = self.case.finding;
        // It cannot dismiss what it did not see.
        let trust = match finding.has_others() {
            true => Trust::Trial,
            false => self.case.trust,
        };
        status(finding.questions(), &self.answers, self.case.limits, trust)
    }

    /// `is_all_there` is false if an answer or the code of a helper is missing.
    fn done(self, is_all_there: bool) -> Next<'a> {
        let finding = self.case.finding;
        // The question about the route is ours and was tested, so it also counts for a rule on
        // trial.
        let mut status = self.status();
        if self.is_unlikely() {
            status = Status::Unlikely;
        } else if !is_all_there && status != Status::Open {
            status = Status::Untriaged;
        }
        let questions = finding.questions().iter();
        let evidence = EvidenceInfo {
            questions: questions.map(|q| (q.name(), q.text())).collect(),
            code: self.evidence.state,
        };
        Next::Done(Verdict {
            status,
            answers: self.answers,
            wrong_route: self.wrong_route,
            helpers: self.found,
            code: self.code,
            evidence: Some(evidence),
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
