use std::collections::BTreeMap;

use rayon::prelude::*;
use zeroday_sdk::{Finding, Limits, Sources, Trust};

use crate::queue::{MAX_REQUESTS, ask_all};
use crate::reading::{Next, Reading};
use crate::{Cache, Cost, EvidenceInfo, Judge, Request, Status, Verdict};

/// How many findings we read the code of at once, so that a scan does not need too much memory.
const MAX_OPEN: usize = 2_000;

/// How much evidence is kept for the results, in bytes. A real project has a few MB.
const MAX_EVIDENCE: usize = 50_000_000;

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
    /// How sure the model has to be, and how much it sees.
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
    /// How many verdicts have no evidence, because there would be too much in all.
    pub without_evidence: usize,
}

impl Triaged {
    /// Findings with a very long route are unlikely, and those without questions are open.
    /// Nobody knows about the others.
    pub fn without_asking(cases: &[Case]) -> Self {
        let status_of = |case: &Case| {
            if case.finding.is_long() {
                // Every step can be wrong, so with this many, one nearly always is.
                Status::Unlikely
            } else if case.finding.questions().is_empty() {
                Status::Open
            } else {
                Status::Untriaged
            }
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
        self.run_up_to(MAX_REQUESTS, MAX_EVIDENCE, sources, cases)
    }

    /// Sends `limit` requests at most, for all rounds together, and keeps `room` bytes of
    /// evidence.
    fn run_up_to(
        &self,
        limit: usize,
        mut room: usize,
        sources: &Sources,
        cases: &[Case],
    ) -> Triaged {
        let mut all = Triaged::without_asking(cases);
        for (part, some) in cases.chunks(MAX_OPEN).enumerate() {
            self.run_some(limit, sources, some, part * MAX_OPEN, &mut all, &mut room);
        }
        all
    }

    /// Decides about some of the findings. `before` is how many come before these, and `room`
    /// is how much evidence can still be kept.
    fn run_some(
        &self,
        limit: usize,
        sources: &Sources,
        cases: &[Case],
        before: usize,
        all: &mut Triaged,
        room: &mut usize,
    ) {
        let mut open = Vec::new();
        for (number, reading) in self.readings(sources, cases) {
            match reading {
                Some(reading) => open.push((before + number, reading)),
                None => all.too_long.push(before + number),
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
            all.failure = all.failure.take().or(asked.failure);
            let answered = std::mem::take(&mut open).into_iter().zip(asked.answers);
            for ((number, reading), answers) in answered {
                match reading.after(answers, sources) {
                    Next::Ask(reading) => open.push((number, reading)),
                    Next::Done(mut verdict) => {
                        let size = verdict.evidence.as_ref().map_or(0, EvidenceInfo::size);
                        match room.checked_sub(size) {
                            Some(left) => *room = left,
                            None => {
                                verdict.evidence = None;
                                all.without_evidence += 1;
                            }
                        }
                        all.verdicts[number] = verdict;
                    }
                }
            }
        }
    }

    /// Every finding that we ask about, with its number. It is `None` if there is too much
    /// code.
    fn readings<'c>(
        &self,
        sources: &Sources,
        cases: &[Case<'c>],
    ) -> Vec<(usize, Option<Reading<'c>>)> {
        // By file, so that each is only opened once.
        let mut files: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (number, case) in cases.iter().enumerate() {
            if !case.finding.is_long() && !case.finding.questions().is_empty() {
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

    /// Tries the code between `[[` and `]]` with a judge that always says yes.
    fn with_yes(code: &str, then: impl FnOnce(&Triage, &Sources, Case)) {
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
            then(&triage, sources, case);
        });
    }

    #[test]
    fn many_findings_are_read_in_parts() {
        with_yes("fn f() { [[1 + 1]]; }", |triage, sources, case| {
            let count = MAX_OPEN + 5;
            let all = triage.run(sources, &vec![case; count]);
            let verdicts = || all.verdicts.iter();
            assert!(verdicts().all(|one| one.status == Status::Dismissed));
            assert!(verdicts().all(|one| one.evidence.is_some()));
            assert_eq!((all.verdicts.len(), all.without_evidence), (count, 0));

            let size = all.verdicts[0].evidence.as_ref().unwrap().size();
            let all = triage.run_up_to(MAX_REQUESTS, 2 * size, sources, &[case; 5]);
            let kept: Vec<bool> = all.verdicts.iter().map(|v| v.evidence.is_some()).collect();
            assert_eq!(kept, [true, true, false, false, false]);
            assert_eq!(all.without_evidence, 3);
        });
    }

    #[test]
    fn all_rounds_share_one_limit() {
        let code = "fn f() { [[a()]]; } fn a() { b() } fn b() { c() } fn c() {}";
        with_yes(code, |triage, sources, case| {
            for (limit, sent, status) in [
                (5, 4, Status::Dismissed),
                (4, 4, Status::Dismissed),
                (3, 3, Status::Untriaged),
            ] {
                let all = triage.run_up_to(limit, MAX_EVIDENCE, sources, &[case]);
                assert_eq!((all.asked, all.verdicts[0].status), (sent, status));
                assert_eq!(all.failure.is_some(), limit < 4);
            }
        });
    }
}
