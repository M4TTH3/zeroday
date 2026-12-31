//! Finds out which functions always do something, on every way through them.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use zeroday_ast::{Certainty, ExitKind, Guess, Place, Walk};

use crate::error_end::Spot;
use crate::{Code, Exit, Kind, ProjectCx, RuleRun};

impl<'a> Code<'a> {
    /// Whether something with this name surely went well once this code is done. It finds the calls
    /// of it, and of each function of yours that always calls it before it ends well, also through
    /// others. With this, the questions about the order also work if somebody moved the call into a
    /// helper.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Deletes that nobody checked the permission for.
    /// fn unchecked<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut deletes = cx.calls("crate::db::delete");
    ///     deletes.retain(|delete| {
    ///         !delete.is_always_after(|code| code.always_calls("crate::auth::check"))
    ///     });
    ///     deletes
    /// }
    /// ```
    ///
    /// For a function, it says whether that always calls it. `false` for a closure, because nobody
    /// knows whether it runs.
    ///
    /// A helper that leaves with an error before the call still counts, because most code then
    /// stops too. One that gives a `StatusCode::FORBIDDEN` without an `Err` does not count, because
    /// the code after it can go on. If a call can go to several functions, all of them have to do
    /// it.
    ///
    /// **This is for something that has to go well, such as a check or a line in the audit log. So it
    /// counts from where somebody looks at its error.** In `check()?`, that is right away. But in
    /// `let r = check(); delete(); r?;`, it is the `r` at the end, so nobody checked before the
    /// `delete()`. The same is so for `try_join!(check(), delete())?`, which runs both at the same
    /// time. So ask this about all code, as in the example, and not only about calls.
    ///
    /// A call does not count if nobody looks at its error, as in `check();`, `let _ = check();`,
    /// `check().ok();` or `spawn(check());`. The code goes on there, whatever the check said. An
    /// `async` one also needs an `.await` or a `join!`, because it never runs without that. It can be
    /// in a list or a `JoinSet` before that. In `timeout(limit, check()).await?`, the `?` only says
    /// that there was enough time, so it takes one more. If zeroday cannot follow the error, the call
    /// does not count either.
    ///
    /// If you cannot do more when it fails, as with `let _ = remove_file(path);`, use
    /// [`Code::always_tries`].
    ///
    /// A `false` or a `None` is no error. So with a check that gives a `bool`, a `check();` counts,
    /// and so does an `if !check() { warn!("no"); }`. To ask whether the code goes on after a no, use
    /// [`Code::is_allowed_by`].
    ///
    /// Names work like in [`Code::is_surely_named`]. Only a single name such as `commit` also fits
    /// every method called that. So write `crate::auth::check` for your own function, or somebody
    /// else's `check` counts too. For more than a name, use [`ProjectCx::always`].
    ///
    /// # Panics
    ///
    /// If nothing can have this name.
    pub fn always_calls(self, name: &str) -> bool {
        self.always_does("always_calls", name, false)
    }

    /// Like [`Code::always_calls`], and a call also counts if it fails and nobody looks at that, as
    /// in `let _ = remove_file(path);`, `remove_file(path).ok();` or `drop(remove_file(path))`. That
    /// is the usual way to clean up, as you cannot do more if it fails.
    ///
    /// ```
    /// use zeroday_sdk::{Code, Exit, FileCx};
    ///
    /// /// Every way out of a function that leaves its temporary file there.
    /// fn left_there<'a>(cx: &FileCx<'a>) -> Vec<Exit<'a>> {
    ///     let files = cx.calls("crate::temp::create").into_iter();
    ///     let exits = files.flat_map(|file| {
    ///         file.exits_without(|code| code.always_tries("std::fs::remove_file"))
    ///     });
    ///     exits.collect()
    /// }
    /// ```
    ///
    /// A helper has to do it on every way, also before it ends with an error. After
    /// `sync(path)?; remove_file(path)`, the file is still there if the `sync` fails. Only a panic
    /// before it does not matter.
    ///
    /// An `async` call has to run, so `let _ = tokio::fs::remove_file(path);` does not count, and with
    /// `let later = remove_file(path); later.await;`, it is the `.await`. In a `spawn(..)`, it does count.
    ///
    /// Do not use this for a check. After `let _ = check(user);`, the code goes on for everybody. It
    /// is also wrong for something that has to be there, such as a line in the audit log. For more
    /// than a name, use [`Always::also_if_it_fails`].
    ///
    /// # Panics
    ///
    /// If nothing can have this name.
    pub fn always_tries(self, name: &str) -> bool {
        self.always_does("always_tries", name, true)
    }

    fn always_does(self, question: &'static str, name: &str, also_if_it_fails: bool) -> bool {
        self.run.check_name(question, name);
        let is_it = |code: Code| {
            code.is_call() && (code.has_single_name(name) || code.is_surely_named(name))
        };
        let find = || Doers::find(self.run, is_it, also_if_it_fails);
        let sources = self.sources();
        let doers = sources.always_calling(name, also_if_it_fails, find);
        doers.get().is_some_and(|doers| doers.did_it_at(self))
    }

    /// Whether this only goes to these functions.
    fn only_goes_to(self, functions: &HashSet<Place>) -> bool {
        let targets = self.possible_bodies().unwrap_or_default();
        let mut targets = targets.iter();
        let is_one = |target: &Code| functions.contains(&target.place);
        targets.next().is_some_and(is_one) && targets.all(is_one)
    }
}

/// Which code always does something, from [`ProjectCx::always`].
pub struct Always<'a, 's> {
    run: &'a RuleRun<'a>,
    wanted: Box<dyn Fn(Code<'a>) -> bool + 's>,
    also_if_it_fails: bool,
    /// Found with the first question.
    doers: OnceCell<Doers>,
}

impl<'a> ProjectCx<'a> {
    /// Finds out which functions of the project always do something that `wanted` accepts before
    /// they end well. This is [`Code::always_calls`] for more than a name, so a call only counts from
    /// where somebody looks at its error. If you cannot do more when it fails, as when you clean up,
    /// add [`Always::also_if_it_fails`].
    ///
    /// ```
    /// use zeroday_sdk::{Findings, ProjectCx, words};
    ///
    /// /// Every handler has to write to the audit log, itself or through others.
    /// fn check_project(cx: &ProjectCx, out: &mut Findings) {
    ///     let audits = cx.always(|code| words(code.name()).any(|word| word == "audit"));
    ///     for endpoint in cx.endpoints() {
    ///         for handler in endpoint.handlers() {
    ///             if !audits.done_by(handler) {
    ///                 out.report(handler, "write to the audit log");
    ///             }
    ///         }
    ///     }
    /// }
    /// ```
    ///
    /// To ask it about code before something, write a function with a lifetime. A closure such as
    /// `|code: Code| ..` does not compile here.
    ///
    /// ```
    /// use zeroday_sdk::{Always, Code};
    ///
    /// fn is_after_audit<'a>(code: Code<'a>, audits: &Always<'a, '_>) -> bool {
    ///     code.is_always_after(|before| audits.done_by(before))
    /// }
    /// ```
    ///
    /// This reads the whole project once, so do not call it for each function.
    ///
    /// # Panics
    ///
    /// For [`FileCx::project`](crate::FileCx::project), since that would read the whole project
    /// for each file.
    pub fn always<'s>(self, wanted: impl Fn(Code<'a>) -> bool + 's) -> Always<'a, 's> {
        self.assert_whole("always");
        Always {
            run: self.run,
            wanted: Box::new(wanted),
            also_if_it_fails: false,
            doers: OnceCell::new(),
        }
    }
}

impl<'a> Always<'a, '_> {
    /// Also counts a call that can fail while nobody looks at that, as in
    /// `let _ = remove_file(path);`. This is [`Code::always_tries`] for more than a name. A function
    /// then has to do it on every way, also before it ends with an error.
    ///
    /// ```
    /// use zeroday_sdk::{Findings, ProjectCx, words};
    ///
    /// /// Everything that makes a temporary file also has to remove one.
    /// fn check_project(cx: &ProjectCx, out: &mut Findings) {
    ///     let removes = cx
    ///         .always(|code| words(code.name()).any(|word| word == "remove"))
    ///         .also_if_it_fails();
    ///     for file in cx.calls("crate::temp::create") {
    ///         if !file.exits_without(|code| removes.done_by(code)).is_empty() {
    ///             out.report(file, "remove this file on every way out");
    ///         }
    ///     }
    /// }
    /// ```
    ///
    /// Leave it out for a check. After `let _ = check(user);`, the code goes on for everybody.
    #[must_use]
    pub fn also_if_it_fails(mut self) -> Self {
        self.also_if_it_fails = true;
        self.doers = OnceCell::new();
        self
    }

    /// Whether something wanted surely went well once this code is done, or whether this is a function
    /// that always does it. So it also fits into [`Code::is_always_after`] and
    /// [`Code::exits_without`]. For a call where somebody only looks at the error later, that place
    /// counts, see [`Code::always_calls`].
    pub fn done_by(&self, code: Code<'a>) -> bool {
        let find = || Doers::find(self.run, &self.wanted, self.also_if_it_fails);
        let is_other = !code.is_call() && !matches!(code.kind(), Kind::Function { .. });
        is_other && (self.wanted)(code) || self.doers.get_or_init(find).did_it_at(code)
    }
}

/// Where the project surely did something. For a check, that is where somebody looks at its error. To
/// clean up, it is where the call ran.
#[derive(Default)]
pub(crate) struct Doers {
    /// The functions that always do it before they end well. To clean up, they also do it before an
    /// error.
    functions: HashSet<Place>,
    /// The code that only runs after it.
    after: HashSet<Place>,
    also_if_it_fails: bool,
}

impl Doers {
    fn find<'a>(
        run: &'a RuleRun<'a>,
        wanted: impl Fn(Code<'a>) -> bool,
        also_if_it_fails: bool,
    ) -> Self {
        let mut doers = Doers {
            also_if_it_fails,
            ..Doers::default()
        };
        // We already know about the functions that this one calls.
        for code in leading_to(run, &wanted) {
            doers.look_into(code, &wanted);
            if !matches!(code.kind(), Kind::Function { .. }) {
                continue;
            }
            let is_other = |code: Code<'a>| !code.is_call() && wanted(code);
            let exits = code.exits_without(|code| doers.did_it_at(code) || is_other(code));
            let is_fine = |exit: &Exit| match also_if_it_fails {
                true => exit.kind == ExitKind::Panic,
                false => exit.is_error(),
            };
            if exits.iter().all(is_fine) {
                doers.functions.insert(code.place);
            }
        }
        doers
    }

    /// Whether this is such a function, or code after which it was surely done.
    fn did_it_at(&self, code: Code) -> bool {
        self.after.contains(&code.place) || self.functions.contains(&code.place)
    }

    /// Finds where the calls in some code did it.
    fn look_into<'a>(&mut self, code: Code<'a>, wanted: impl Fn(Code<'a>) -> bool) {
        // One place can be about several calls, as after `if x { check(a) } else { check(b) }`.
        let mut calls_at: HashMap<Code<'a>, (bool, Vec<Code<'a>>)> = HashMap::new();
        for call in code.inside().filter(|code| code.is_call()) {
            let is_wanted = wanted(call);
            if !is_wanted && !call.only_goes_to(&self.functions) {
                continue;
            }
            // After a helper that gives a `None`, nobody knows if it got to the call.
            let end = call.error_end(!is_wanted);
            let spots: Vec<Spot> = match self.also_if_it_fails {
                true => end.runs.iter().filter_map(|run| run.at).collect(),
                false => end.seen,
            };
            for spot in spots {
                if spot.is_right_after(call) {
                    self.after.insert(call.place);
                }
                let (is_direct, calls) = calls_at.entry(spot.code).or_default();
                *is_direct |= spot.is_direct;
                calls.push(call);
            }
        }
        let sure = calls_at.into_iter().filter(|(code, (is_direct, calls))| {
            let spot = Spot {
                code: *code,
                is_direct: *is_direct,
            };
            spot.is_behind(calls)
        });
        self.after.extend(sure.map(|(code, _)| code.place));
    }
}

/// Every function of the project that can end up doing something wanted. One that calls another
/// comes after that, unless they call each other.
pub(crate) fn functions_leading_to<'a>(
    run: &'a RuleRun<'a>,
    wanted: impl Fn(Code<'a>) -> bool,
) -> Vec<Code<'a>> {
    let mut all = leading_to(run, wanted);
    all.retain(|code| matches!(code.kind(), Kind::Function { .. }));
    all
}

/// The same with other code that calls something, such as the value of a `static`.
fn leading_to<'a>(run: &'a RuleRun<'a>, wanted: impl Fn(Code<'a>) -> bool) -> Vec<Code<'a>> {
    let at = |place: Place| Code::new(run, place);
    let project = run.sources.project();
    let calls = project.calls();
    let walk = Walk {
        stop: None,
        least: Certainty::OneOfFew,
        with_tests: true,
    };
    let mut functions: Vec<Place> = calls
        .in_order(|_| Guess::Any)
        .into_iter()
        .flatten()
        .collect();
    let all = functions.iter().flat_map(|&function| at(function).inside());
    let found = all.filter(|&code| wanted(code)).map(|code| code.place);
    let leads = calls.leading_to(project, found, walk);
    let leads: HashSet<Place> = leads.functions().collect();
    functions.retain(|place| leads.contains(place));
    functions.into_iter().map(at).collect()
}
