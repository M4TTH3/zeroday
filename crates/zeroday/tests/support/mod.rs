//! What the tests share. Not every file uses all of it.
#![allow(dead_code)]

use zeroday::sdk::{FileCx, Finding, Findings, Plugin, ProjectCx};
use zeroday::{Check, check};
use zeroday_rust::thread_time;

/// A rule made from a function, which runs on `src/lib.rs`.
struct Rule<F>(F);

impl<F: Fn(FileCx, &mut Findings) + Send + Sync> Plugin for Rule<F> {
    fn id(&self) -> &'static str {
        "rule"
    }

    fn check_file(&self, cx: &FileCx, out: &mut Findings) {
        if cx.path() == "src/lib.rs" {
            limited(|| (self.0)(*cx, out));
        }
    }
}

/// What a rule finds in some files.
pub fn run(
    files: &[(&str, &str)],
    rule: impl Fn(FileCx, &mut Findings) + Send + Sync + 'static,
) -> Vec<Finding> {
    let add = |check: Check, (path, text): &(&str, &str)| check.file(path, text);
    files.iter().fold(check(Rule(rule)), add).run()
}

/// A rule made from a function that looks at the whole project.
struct ProjectRule<F>(F);

impl<F: Fn(ProjectCx, &mut Findings) + Send + Sync> Plugin for ProjectRule<F> {
    fn id(&self) -> &'static str {
        "rule"
    }

    fn check_project(&self, cx: &ProjectCx, out: &mut Findings) {
        limited(|| (self.0)(*cx, out));
    }
}

/// Like [`run`], for a rule that looks at the whole project.
pub fn run_once(
    files: &[(&str, &str)],
    rule: impl Fn(ProjectCx, &mut Findings) + Send + Sync + 'static,
) -> Vec<Finding> {
    let add = |check: Check, (path, text): &(&str, &str)| check.file(path, text);
    files.iter().fold(check(ProjectRule(rule)), add).run()
}

/// A rule that asks something about a project, and reports each line of the answer.
fn asks(
    ask: impl Fn(&ProjectCx) -> Vec<String> + Send + Sync + 'static,
) -> impl Fn(ProjectCx, &mut Findings) + Send + Sync + 'static {
    move |cx, out| {
        let file = cx.files().next().unwrap();
        // The same line can be there twice, so all of them are one message.
        out.report(file.code(), ask(&cx).join("\n"));
    }
}

/// What a question about some code gives, one line for each answer.
pub fn answers(
    code: &str,
    ask: impl Fn(&ProjectCx) -> Vec<String> + Send + Sync + 'static,
) -> Vec<String> {
    let findings = run_once(&[("src/lib.rs", code)], asks(ask));
    let lines = findings[0].message().split('\n');
    lines.map(str::to_owned).collect()
}

/// The problems of a scan with a rule that asks this.
pub fn problems(
    code: &str,
    ask: impl Fn(&ProjectCx) -> Vec<String> + Send + Sync + 'static,
) -> Vec<String> {
    let rule = ProjectRule(asks(ask));
    check(rule).file("src/lib.rs", code).problems()
}

/// The messages of a rule for some files.
pub fn messages(
    files: &[(&str, &str)],
    rule: impl Fn(FileCx, &mut Findings) + Send + Sync + 'static,
) -> Vec<String> {
    let findings = run(files, rule).into_iter();
    findings
        .map(|finding| finding.message().to_owned())
        .collect()
}

/// Asks something in a rule, and stops if a processor works on it for too long, no matter what else
/// the computer is busy with. It all runs on one thread, so that we see the work of every part.
///
/// The rules of [`run`] and the like have such a limit anyway, but only for what runs on their own
/// thread. That is enough for all that looks at one function.
#[track_caller]
pub fn in_time<T: Send>(ask: impl FnOnce() -> T + Send) -> T {
    // A check has its own threads. From the outside, there is only somebody who waits.
    let is_in_rule = rayon::current_thread_index().is_some();
    assert!(is_in_rule, "this only sees the work inside of a rule");
    let one = rayon::ThreadPoolBuilder::new().num_threads(1);
    one.build().unwrap().install(|| limited(ask))
}

#[track_caller]
fn limited<T>(ask: impl FnOnce() -> T) -> T {
    let start = thread_time();
    let answer = ask();
    let time = thread_time() - start;
    assert!(time.as_secs() < 15, "{time:?}");
    answer
}
