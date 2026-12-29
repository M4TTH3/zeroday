use std::collections::BTreeMap;

use rayon::prelude::*;
use zeroday_sdk::{Finding, Limits, Sources, Trust};

use crate::evidence::evidence;
use crate::queue::{MAX_REQUESTS, ask_all};
use crate::{Answers, Cache, Cost, Judge, Request, Status, verdict};

/// How to get answers.
pub struct Triage<'a> {
    /// Who answers, or why there is nobody to ask. Saved answers work either way.
    pub judge: Result<&'a dyn Judge, &'a str>,
    /// The name of the model.
    pub model: &'a str,
    /// Where answers are saved.
    pub cache: &'a Cache,
}

/// A finding to decide about, with the settings of its rule.
#[derive(Clone, Copy, Debug)]
pub struct Case<'a> {
    /// The finding.
    pub finding: &'a Finding,
    /// How sure the model has to be.
    pub limits: Limits,
    /// Whether the model may dismiss it.
    pub trust: Trust,
}

/// What we think of every finding.
#[derive(Debug, Default)]
pub struct Triaged {
    /// One for each finding, in the same order.
    pub verdicts: Vec<Verdict>,
    /// How many requests were sent.
    pub asked: usize,
    /// How many were answered from the cache.
    pub from_cache: usize,
    /// What the requests cost.
    pub cost: Cost,
    /// The first thing that went wrong.
    pub failure: Option<String>,
    /// The numbers of findings with too much code around them to ask about.
    pub too_long: Vec<usize>,
}

/// What we think of one finding.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    /// What should happen with it.
    pub status: Status,
    /// The answers that led to it.
    pub answers: Answers,
}

impl Verdict {
    /// For a finding that has no answers.
    pub fn without_answers(status: Status) -> Self {
        Verdict {
            status,
            answers: Answers::new(),
        }
    }
}

impl Triaged {
    /// Leaves every finding with a question untriaged.
    pub fn without_asking(cases: &[Case]) -> Self {
        Triaged {
            verdicts: undecided(cases),
            ..Triaged::default()
        }
    }
}

/// Findings without questions are open. Nobody knows about the others.
fn undecided(cases: &[Case]) -> Vec<Verdict> {
    let status_of = |case: &Case| match case.finding.questions().is_empty() {
        true => Status::Open,
        false => Status::Untriaged,
    };
    cases
        .iter()
        .map(|case| Verdict::without_answers(status_of(case)))
        .collect()
}

impl Triage<'_> {
    /// Decides about every finding.
    pub fn run(&self, sources: &Sources, cases: &[Case]) -> Triaged {
        let mut verdicts = undecided(cases);
        let mut numbers = Vec::new();
        let mut requests = Vec::new();
        let mut too_long = Vec::new();
        for (number, request) in self.requests(sources, cases) {
            match request {
                Some(request) => {
                    numbers.push(number);
                    requests.push(request);
                }
                None => too_long.push(number),
            }
        }
        let asked = ask_all(self.judge, self.cache, &requests, MAX_REQUESTS);
        for (number, answers) in numbers.into_iter().zip(asked.answers) {
            let case = cases[number];
            let answers = answers.unwrap_or_default();
            // It cannot dismiss what it did not see.
            let trust = match case.finding.has_others() {
                true => Trust::Trial,
                false => case.trust,
            };
            verdicts[number] = Verdict {
                status: verdict::status(case.finding.questions(), &answers, case.limits, trust),
                answers,
            };
        }
        Triaged {
            verdicts,
            asked: asked.sent,
            from_cache: asked.from_cache,
            cost: asked.cost,
            failure: asked.failure,
            too_long,
        }
    }

    /// A request for every finding with a question, with its number. It is
    /// `None` if there is too much code.
    fn requests(&self, sources: &Sources, cases: &[Case]) -> Vec<(usize, Option<Request>)> {
        // By file, so that each is only opened once.
        let mut files: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (number, case) in cases.iter().enumerate() {
            if !case.finding.questions().is_empty() {
                files.entry(case.finding.path()).or_default().push(number);
            }
        }
        let ask = |(path, numbers): (&str, Vec<usize>)| {
            let opened = sources.open(path)?;
            let requests = numbers.into_iter().map(|number| {
                let finding = cases[number].finding;
                let evidence = evidence(sources, finding, &opened);
                let request = |evidence| Request::new(self.model, evidence, finding.questions());
                (number, evidence.map(request))
            });
            Some(requests.collect::<Vec<_>>())
        };
        files.into_par_iter().filter_map(ask).flatten().collect()
    }
}
