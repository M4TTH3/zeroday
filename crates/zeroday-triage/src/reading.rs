//! Leads one finding from its code to a verdict.

use zeroday_ast::Project;
use zeroday_sdk::{Opened, Question, Sources, Trust};

use crate::evidence::evidence;
use crate::helpers::{Helper, helpers};
use crate::verdict::status;
use crate::{Answers, Case, HelperInfo, Request, Verdict};

/// How many helpers we ask about.
const MAX_HELPERS: usize = 100;

/// How long the name of a helper can be. It goes into a question, so a long one could try
/// to tell the model what to answer.
const MAX_NAME: usize = 64;

/// A finding that the model is asked about.
pub struct Reading<'a> {
    case: Case<'a>,
    helpers: Vec<Helper>,
}

impl<'a> Reading<'a> {
    /// Collects the code and the questions. `opened` is the file of the finding. Gives
    /// `None` if it is too much code to judge well.
    pub fn start(
        model: &str,
        sources: &Sources,
        case: Case<'a>,
        opened: &Opened,
    ) -> Option<(Self, Request)> {
        let evidence = evidence(sources, case.finding, opened)?;
        let (project, most) = (sources.project(), MAX_HELPERS + 1);
        let helpers = helpers(project, &evidence.shown, most, case.is_example);
        let own = |q: &Question| (q.name().to_owned(), q.text().to_owned());
        let own = case.finding.questions().iter().map(own);
        let code = match evidence.state.contains_key("function") {
            true => "`function`",
            false => "the code in `nearby`",
        };
        let questions = own.chain(questions_about(&helpers, code));
        let request = Request::new(model, evidence, questions);
        Some((Reading { case, helpers }, request))
    }

    /// What the answers say.
    pub fn verdict(self, mut answers: Answers, project: &Project) -> Verdict {
        let mut unseen = Vec::new();
        for (number, helper) in self.helpers.iter().enumerate() {
            let question = question_name(number, helper);
            let answer = question.and_then(|name| answers.remove(&name));
            if answer.is_none_or(|sure| matters(sure, helper)) {
                unseen.push(info(helper, answer, project));
            }
        }
        let finding = self.case.finding;
        // It cannot dismiss what it did not see.
        let trust = match finding.has_others() || !unseen.is_empty() {
            true => Trust::Trial,
            false => self.case.trust,
        };
        Verdict {
            status: status(finding.questions(), &answers, self.case.limits, trust),
            answers,
            helpers: unseen,
        }
    }
}

/// Asks about each helper whether the reported code depends on it. With the name of each
/// question. `code` is what the model sees.
fn questions_about(helpers: &[Helper], code: &str) -> impl Iterator<Item = (String, String)> {
    helpers
        .iter()
        .enumerate()
        .filter_map(move |(number, helper)| {
            let kind = if helper.is_type { "the type " } else { "" };
            let text = format!(
                "Does {code} rely on {kind}`{}` to check, clean, limit or change a value that is \
             used in `matched`, or to decide if `matched` runs?",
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

fn info(helper: &Helper, matters: Option<f64>, project: &Project) -> HelperInfo {
    let only = match helper.code[..] {
        [place] if helper.is_whole => Some(place),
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
    }
}
