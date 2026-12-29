use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::{Answers, Cache, Cost, Judge, Reply, Request};

/// How many requests are open at once.
const AT_ONCE: usize = 8;

/// Jev seems to be down after this many failures in a row.
const MAX_FAILURES: usize = 5;

/// This usually costs about a dollar, and less than ten if each one is as long as it can
/// be. So it is a limit for accidents and for somebody who wants to run up a bill.
pub const MAX_REQUESTS: usize = 20_000;

/// What happened with a list of requests.
#[derive(Debug, Default)]
pub struct Asked {
    /// The answers for each request, or `None` if there are none.
    pub answers: Vec<Option<Answers>>,
    /// How many requests were sent.
    pub sent: usize,
    /// How many were answered from the cache.
    pub from_cache: usize,
    /// What the ones that were sent cost.
    pub cost: Cost,
    /// The first thing that went wrong.
    pub failure: Option<String>,
}

/// Answers every request, from the cache if possible. Equal requests are only
/// sent once, and `most` of them in all.
pub fn ask_all(
    judge: Result<&dyn Judge, &str>,
    cache: &Cache,
    requests: &[Request],
    most: usize,
) -> Asked {
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut different: Vec<&Request> = Vec::new();
    let mut places = Vec::new();
    for request in requests {
        let number = *numbers.entry(request.fingerprint()).or_insert_with(|| {
            different.push(request);
            different.len() - 1
        });
        places.push(number);
    }

    let saved = different.iter().map(|request| cache.load(request));
    let mut answers: Vec<Option<Answers>> = saved.collect();
    let is_open = |&number: &usize| answers[number].is_none();
    let open: Vec<usize> = (0..different.len()).filter(is_open).collect();
    let from_cache = different.len() - open.len();

    let work = Work::default();
    match judge {
        Err(why) if !open.is_empty() => work.fail(why.to_owned()),
        Err(_) => {}
        Ok(judge) => {
            let todo = &open[..open.len().min(most)];
            std::thread::scope(|scope| {
                for _ in 0..AT_ONCE.min(todo.len()) {
                    scope.spawn(|| work.run(judge, cache, todo, &different));
                }
            });
            if todo.len() < open.len() {
                work.fail(format!(
                    "there were more than {MAX_REQUESTS} requests, so some were not sent"
                ));
            }
        }
    }
    for (number, answer) in work.done.into_inner().unwrap_or_default() {
        answers[number] = Some(answer);
    }
    Asked {
        answers: places.iter().map(|&n| answers[n].clone()).collect(),
        sent: work.sent.into_inner(),
        from_cache,
        cost: work.cost.into_inner().unwrap_or_default(),
        failure: work.failure.into_inner().unwrap_or_default(),
    }
}

#[derive(Default)]
struct Work {
    next: AtomicUsize,
    sent: AtomicUsize,
    /// Failures since the last answer.
    failures: AtomicUsize,
    stopped: AtomicBool,
    done: Mutex<Vec<(usize, Answers)>>,
    cost: Mutex<Cost>,
    failure: Mutex<Option<String>>,
}

impl Work {
    fn run(&self, judge: &dyn Judge, cache: &Cache, todo: &[usize], requests: &[&Request]) {
        while !self.stopped.load(Ordering::Relaxed) {
            let Some(&number) = todo.get(self.next.fetch_add(1, Ordering::Relaxed)) else {
                return;
            };
            let request = requests[number];
            self.sent.fetch_add(1, Ordering::Relaxed);
            match judge.ask(request) {
                Ok(Reply {
                    answers,
                    cost: price,
                }) => {
                    self.failures.store(0, Ordering::Relaxed);
                    cache.save(request, &answers);
                    if let Ok(mut cost) = self.cost.lock() {
                        *cost += price;
                    }
                    if let Ok(mut done) = self.done.lock() {
                        done.push((number, answers));
                    }
                }
                Err(failure) => {
                    let failures = self.failures.fetch_add(1, Ordering::Relaxed) + 1;
                    if failure.is_final || failures == MAX_FAILURES {
                        self.stopped.store(true, Ordering::Relaxed);
                    }
                    self.fail(failure.what);
                }
            }
        }
    }

    fn fail(&self, what: String) {
        if let Ok(mut failure) = self.failure.lock() {
            failure.get_or_insert(what);
        }
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::Failure;
    use crate::evidence::Evidence;

    /// Says yes to everything but `bad`, and counts.
    struct Fake {
        asked: AtomicUsize,
        is_final: bool,
    }

    impl Judge for Fake {
        fn ask(&self, request: &Request) -> Result<Reply, Failure> {
            self.asked.fetch_add(1, Ordering::Relaxed);
            match request.state()["matched"].starts_with("bad") {
                true => Err(Failure {
                    what: "no".into(),
                    is_final: self.is_final,
                }),
                false => Ok(Reply {
                    answers: Answers::from([("q".into(), 1.0)]),
                    cost: Cost {
                        tokens: Some(10),
                        dollars: Some(0.25),
                    },
                }),
            }
        }
    }

    fn fake(is_final: bool) -> Fake {
        Fake {
            asked: AtomicUsize::new(0),
            is_final,
        }
    }

    fn request(code: String) -> Request {
        let evidence = Evidence::of([("matched", code)]);
        Request::new("m", evidence, [("q".to_owned(), "?".to_owned())])
    }

    fn ask(judge: Result<&dyn Judge, &str>, cache: &Cache, requests: &[Request]) -> Asked {
        ask_all(judge, cache, requests, MAX_REQUESTS)
    }

    #[test]
    fn equal_requests_are_sent_once() {
        let judge = fake(false);
        let requests = ["a", "b", "a"].map(|code| request(code.into()));
        let asked = ask(Ok(&judge), &Cache::none(), &requests);
        assert_eq!(asked.answers.iter().flatten().count(), 3);
        assert_eq!((asked.sent, judge.asked.into_inner()), (2, 2));
        assert_eq!(
            (asked.cost.tokens, asked.cost.dollars),
            (Some(20), Some(0.5))
        );
    }

    #[test]
    fn saved_answers_are_used() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::at(folder.path(), "");
        let requests = [request("a".into())];
        assert_eq!(ask(Err("no key"), &cache, &requests).answers, [None]);
        ask(Ok(&fake(false)), &cache, &requests);
        let asked = ask(Err("no key"), &cache, &requests);
        assert!(asked.answers[0].is_some());
        assert_eq!((asked.sent, asked.from_cache), (0, 1));
        assert_eq!(asked.cost, Cost::default());
    }

    /// One at a time, so that the order is known.
    #[test]
    fn an_answer_in_between_means_that_jev_is_up() {
        let judge = fake(false);
        let codes = (1..=30).map(|n| match n % MAX_FAILURES {
            0 => format!("good {n}"),
            _ => format!("bad {n}"),
        });
        let requests: Vec<_> = codes.map(request).collect();
        let requests: Vec<_> = requests.iter().collect();
        let work = Work::default();
        let todo: Vec<usize> = (0..30).collect();
        work.run(&judge, &Cache::none(), &todo, &requests);
        assert_eq!(judge.asked.into_inner(), 30);
        assert_eq!(work.done.into_inner().unwrap().len(), 6);
    }

    #[test]
    fn a_scan_has_a_limit() {
        let judge = fake(false);
        let requests: Vec<_> = (0..=10).map(|n| request(n.to_string())).collect();
        let asked = ask_all(Ok(&judge), &Cache::none(), &requests, 10);
        assert_eq!(asked.sent, 10);
        assert_eq!(asked.answers.iter().flatten().count(), 10);
        assert!(asked.failure.unwrap().contains("more than 20000"));
    }

    #[test]
    fn the_first_failure_is_shown() {
        let work = Work::default();
        work.fail("first".to_owned());
        work.fail("second".to_owned());
        assert_eq!(work.failure.into_inner().unwrap().unwrap(), "first");
    }

    #[test]
    fn failures_are_not_saved_and_stop_the_rest() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::at(folder.path(), "");
        let requests: Vec<_> = (0..100).map(|n| request(format!("bad {n}"))).collect();
        for (is_final, most) in [(true, AT_ONCE), (false, AT_ONCE + MAX_FAILURES)] {
            let judge = fake(is_final);
            let asked = ask(Ok(&judge), &cache, &requests);
            assert!(asked.answers.iter().all(Option::is_none));
            assert!(asked.sent <= most, "{}", asked.sent);
            assert_eq!(asked.failure.as_deref(), Some("no"));
        }
        assert_eq!(ask(Err("no key"), &cache, &requests).from_cache, 0);
    }
}
