use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::{Answers, Cache, Judge, Request};

/// How many questions are open at once.
const AT_ONCE: usize = 8;

/// Jev seems to be down after this many failures in a row.
const MAX_FAILURES: usize = 5;

/// 10,000 questions cost less than 20 cents, so this is a limit for accidents
/// and for somebody who wants to run up a bill.
const MAX_REQUESTS: usize = 20_000;

/// What happened with a list of requests.
#[derive(Debug, Default)]
pub struct Asked {
    /// The answers for each request, or `None` if there are none.
    pub answers: Vec<Option<Answers>>,
    /// How many requests were sent.
    pub sent: usize,
    /// How many were answered from the cache.
    pub from_cache: usize,
    /// The first thing that went wrong.
    pub failure: Option<String>,
}

/// Answers every request, from the cache if possible. Equal requests are only
/// sent once.
pub fn ask_all(judge: Result<&dyn Judge, &str>, cache: &Cache, requests: &[Request]) -> Asked {
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut different: Vec<(&Request, String)> = Vec::new();
    let mut places = Vec::new();
    for request in requests {
        let print = request.fingerprint();
        let number = *numbers.entry(print.clone()).or_insert_with(|| {
            different.push((request, print));
            different.len() - 1
        });
        places.push(number);
    }

    let saved = different.iter().map(|(_, print)| cache.load(print));
    let mut answers: Vec<Option<Answers>> = saved.collect();
    let is_open = |&number: &usize| answers[number].is_none();
    let open: Vec<usize> = (0..different.len()).filter(is_open).collect();
    let from_cache = different.len() - open.len();

    let work = Work::default();
    match judge {
        Err(why) if !open.is_empty() => work.fail(why.to_owned()),
        Err(_) => {}
        Ok(judge) => {
            let todo = &open[..open.len().min(MAX_REQUESTS)];
            std::thread::scope(|scope| {
                for _ in 0..AT_ONCE.min(todo.len()) {
                    scope.spawn(|| work.run(judge, cache, todo, &different));
                }
            });
            if todo.len() < open.len() {
                work.fail(format!("a scan sends at most {MAX_REQUESTS} questions"));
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
    failure: Mutex<Option<String>>,
}

impl Work {
    fn run(
        &self,
        judge: &dyn Judge,
        cache: &Cache,
        todo: &[usize],
        requests: &[(&Request, String)],
    ) {
        while !self.stopped.load(Ordering::Relaxed) {
            let Some(&number) = todo.get(self.next.fetch_add(1, Ordering::Relaxed)) else {
                return;
            };
            let (request, print) = &requests[number];
            self.sent.fetch_add(1, Ordering::Relaxed);
            match judge.ask(request) {
                Ok(answers) => {
                    self.failures.store(0, Ordering::Relaxed);
                    cache.save(print, &answers);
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
    use zeroday_sdk::Question;

    use super::*;
    use crate::{Evidence, Failure};

    /// Says yes to everything but `bad`, and counts.
    struct Fake {
        asked: AtomicUsize,
        is_final: bool,
    }

    impl Judge for Fake {
        fn ask(&self, request: &Request) -> Result<Answers, Failure> {
            self.asked.fetch_add(1, Ordering::Relaxed);
            match request.state()["matched"].starts_with("bad") {
                true => Err(Failure {
                    what: "no".into(),
                    is_final: self.is_final,
                }),
                false => Ok(Answers::from([("q".into(), 1.0)])),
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
        let question = Question::new("q", "?", true);
        let evidence = Evidence([("matched", code)].into());
        Request::new("m", evidence, &[question])
    }

    #[test]
    fn equal_requests_are_sent_once() {
        let judge = fake(false);
        let requests = ["a", "b", "a"].map(|code| request(code.into()));
        let asked = ask_all(Ok(&judge), &Cache::none(), &requests);
        assert_eq!(asked.answers.iter().flatten().count(), 3);
        assert_eq!((asked.sent, judge.asked.into_inner()), (2, 2));
    }

    #[test]
    fn saved_answers_are_used() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::at(folder.path());
        let requests = [request("a".into())];
        assert_eq!(ask_all(Err("no key"), &cache, &requests).answers, [None]);
        ask_all(Ok(&fake(false)), &cache, &requests);
        let asked = ask_all(Err("no key"), &cache, &requests);
        assert!(asked.answers[0].is_some());
        assert_eq!((asked.sent, asked.from_cache), (0, 1));
    }

    #[test]
    fn failures_are_not_saved_and_stop_the_rest() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::at(folder.path());
        let requests: Vec<_> = (0..100).map(|n| request(format!("bad {n}"))).collect();
        for (is_final, most) in [(true, AT_ONCE), (false, AT_ONCE + MAX_FAILURES)] {
            let judge = fake(is_final);
            let asked = ask_all(Ok(&judge), &cache, &requests);
            assert!(asked.answers.iter().all(Option::is_none));
            assert!(asked.sent <= most, "{}", asked.sent);
            assert_eq!(asked.failure.as_deref(), Some("no"));
        }
        assert_eq!(ask_all(Err("no key"), &cache, &requests).from_cache, 0);
    }
}
