use std::collections::BTreeMap;

use rayon::prelude::*;
use zeroday_sdk::{Finding, Limits, Sources, Trust};

use crate::queue::{MAX_REQUESTS, ask_all};
use crate::reading::{Next, Reading};
use crate::{Cache, Cost, Judge, Request, Status, Verdict};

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
    /// Whether the code is only an example. It can leave out imports, so a name that
    /// nobody explains is from a library.
    pub is_example: bool,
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

impl Triaged {
    /// Findings without questions are open. Nobody knows about the others.
    pub fn without_asking(cases: &[Case]) -> Self {
        let status_of = |case: &Case| match case.finding.questions().is_empty() {
            true => Status::Open,
            false => Status::Untriaged,
        };
        let verdicts = cases
            .iter()
            .map(|case| Verdict::without_answers(status_of(case)));
        Triaged {
            verdicts: verdicts.collect(),
            ..Triaged::default()
        }
    }
}

impl Triage<'_> {
    /// Decides about every finding.
    pub fn run(&self, sources: &Sources, cases: &[Case]) -> Triaged {
        self.run_up_to(MAX_REQUESTS, sources, cases)
    }

    /// Sends `limit` requests at most, for all rounds together.
    fn run_up_to(&self, limit: usize, sources: &Sources, cases: &[Case]) -> Triaged {
        let mut all = Triaged::without_asking(cases);
        let mut open = Vec::new();
        for (number, reading) in self.readings(sources, cases) {
            match reading {
                Some(reading) => open.push((number, reading)),
                None => all.too_long.push(number),
            }
        }
        while !open.is_empty() {
            let requests = open.iter().map(|(_, reading)| reading.request(self.model));
            let requests: Vec<Request> = requests.collect();
            let left = limit - all.asked;
            let asked = ask_all(self.judge, self.cache, &requests, left);
            all.asked += asked.sent;
            all.from_cache += asked.from_cache;
            all.cost += asked.cost;
            all.failure = all.failure.or(asked.failure);
            let answered = std::mem::take(&mut open).into_iter().zip(asked.answers);
            for ((number, reading), answers) in answered {
                match reading.after(answers, sources) {
                    Next::Ask(reading) => open.push((number, reading)),
                    Next::Done(verdict) => all.verdicts[number] = verdict,
                }
            }
        }
        all
    }

    /// Every finding with a question, with its number. It is `None` if there is too much
    /// code.
    fn readings<'c>(
        &self,
        sources: &Sources,
        cases: &[Case<'c>],
    ) -> Vec<(usize, Option<Reading<'c>>)> {
        // By file, so that each is only opened once.
        let mut files: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (number, case) in cases.iter().enumerate() {
            if !case.finding.questions().is_empty() {
                files.entry(case.finding.path()).or_default().push(number);
            }
        }
        let ask = |(path, numbers): (&str, Vec<usize>)| {
            let opened = sources.open(path)?;
            let readings = numbers.into_iter().map(|number| {
                let reading = Reading::start(sources, cases[number], &opened);
                (number, reading)
            });
            Some(readings.collect::<Vec<_>>())
        };
        files.into_par_iter().filter_map(ask).flatten().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::tests::find;
    use crate::{Failure, Reply};

    /// Says that every helper matters.
    struct Yes;

    impl Judge for Yes {
        fn ask(&self, request: &Request) -> Result<Reply, Failure> {
            let answers = request.names().map(|name| (name.to_owned(), 1.0));
            Ok(Reply {
                answers: answers.collect(),
                cost: Cost::default(),
            })
        }
    }

    #[test]
    fn all_rounds_share_one_limit() {
        let code = "fn f() { [[a()]]; } fn a() { b() } fn b() { c() } fn c() {}";
        find(&[("src/lib.rs", code)], |sources, finding| {
            let mut finding = finding.clone();
            finding.dismiss_if_yes("q", "?");
            let case = Case {
                finding: &finding,
                limits: Limits::new(),
                trust: Trust::Trusted,
                is_example: false,
            };
            let triage = Triage {
                judge: Ok(&Yes),
                model: "m",
                cache: &Cache::none(),
            };
            for (limit, sent, status) in [
                (5, 4, Status::Dismissed),
                (4, 4, Status::Dismissed),
                (3, 3, Status::Untriaged),
            ] {
                let all = triage.run_up_to(limit, sources, &[case]);
                assert_eq!((all.asked, all.verdicts[0].status), (sent, status));
                assert_eq!(all.failure.is_some(), limit < 4);
            }
        });
    }
}
