//! Finds out which functions always do something, on every way through them.

use std::cell::OnceCell;
use std::collections::HashSet;

use zeroday_ast::{Certainty, ExitKind, Gives, Guess, Place, Walk};

use crate::{Code, Exit, Kind, ProjectCx, RuleRun};

impl<'a> Code<'a> {
    /// Whether this is a call of something with this name, or of a function of yours that always
    /// calls it before it ends well, also through others. With this, the questions about the
    /// order also work if somebody moved the call into a helper.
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
    /// For a function, it says whether that always calls it. `false` for other code, also for a
    /// closure, because nobody knows whether it runs.
    ///
    /// A helper that leaves with an error before the call still counts, because most code then
    /// stops too. One that gives a `StatusCode::FORBIDDEN` without an `Err` does not count, because
    /// the code after it can go on. If a call can go to several functions, all of them have to do
    /// it.
    ///
    /// **This is for a check, so a call does not count if nobody looks at its error**, as in
    /// `check();`, `let _ = check();` or `check().ok();`. The code goes on there, whatever the check
    /// said. For something that only has to run, such as `let _ = remove_file(path);`, use
    /// [`Code::always_tries`].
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
    /// is the usual way to clean up, or to write something down.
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
    /// If nobody looks at the error of a helper, as in `let _ = clean_up();`, the helper has to do it
    /// on every way, also before it ends with an error.
    ///
    /// Do not use this for a check. After `let _ = check(user);`, the code goes on for everybody. For
    /// more than a name, use [`Always::also_if_it_fails`].
    ///
    /// # Panics
    ///
    /// If nothing can have this name.
    pub fn always_tries(self, name: &str) -> bool {
        self.always_does("always_tries", name, true)
    }

    fn always_does(self, question: &'static str, name: &str, also_if_it_fails: bool) -> bool {
        let is_function = matches!(self.kind(), Kind::Function { .. });
        if !is_function && !self.is_call() {
            return false;
        }
        self.run.check_name(question, name);
        let is_it = |code: Code| {
            code.is_call()
                && (code.has_single_name(name) || code.is_surely_named(name))
                && (also_if_it_fails || !code.is_error_ignored())
        };
        if is_it(self) {
            return true;
        }
        let find = || Doers::find(self.run, is_it, also_if_it_fails);
        let sources = self.sources();
        let doers = sources.always_calling(name, also_if_it_fails, find);
        doers.get().is_some_and(|doers| match is_function {
            true => doers.functions.contains(&self.place),
            false => doers.do_it_in(self),
        })
    }

    /// Whether the code goes on if this call gives an error, because nobody looks at that. That is
    /// so for `check();`, `let _ = check();`, `check().ok();` and `drop(check())`.
    fn is_error_ignored(self) -> bool {
        let is_result = |code: Code| {
            let ty = code.type_of()?;
            let mut names = ty.names();
            Some(names.any(|name| name.rsplit("::").next() == Some("Result")))
        };
        let mut at = self;
        let mut is_sure = false;
        while let Some(parent) = at.parent() {
            match *parent.kind() {
                Kind::Await { .. } => {}
                Kind::MethodCall { receiver, .. } if receiver == at.place.node => {
                    match parent.gives() {
                        // Only a `Result` has these.
                        Some(Gives::OtherError | Gives::InsideOr) => is_sure = true,
                        Some(Gives::Itself) => is_sure |= is_result(at) == Some(true),
                        _ => return false,
                    }
                }
                Kind::Call { ref args, .. } if parent.name() == "drop" && args.len() == 1 => {
                    return is_sure || is_result(at) == Some(true);
                }
                Kind::Block { ref body, .. } => {
                    let is_line = body.contains(&at.place.node);
                    return is_line && (is_sure || is_result(at) == Some(true));
                }
                Kind::Let { pattern, .. }
                | Kind::Assign {
                    target: pattern, ..
                } => {
                    let name = self.at(pattern);
                    return match name.text() {
                        "_" => is_sure || is_result(at) != Some(false),
                        _ => {
                            let is_unused = matches!(name.kind(), Kind::Binding { .. })
                                && name.variable_uses().is_empty();
                            is_unused && (is_sure || is_result(at) == Some(true))
                        }
                    };
                }
                _ => return false,
            }
            at = parent;
        }
        false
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
    /// they end well. This is [`Code::always_calls`] for more than a name, so a call does not count
    /// if nobody looks at its error. For something that only has to run, as when you clean up, add
    /// [`Always::also_if_it_fails`].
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
    /// `let _ = remove_file(path);`. This is [`Code::always_tries`] for more than a name.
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

    /// Whether this is something wanted, a call of a function that always does it, or such a
    /// function itself. So it also fits into [`Code::is_always_after`] and
    /// [`Code::exits_without`].
    pub fn done_by(&self, code: Code<'a>) -> bool {
        let is_it = |code: Code<'a>| {
            (self.wanted)(code) && (self.also_if_it_fails || !code.is_error_ignored())
        };
        let find = || Doers::find(self.run, is_it, self.also_if_it_fails);
        let doers = || self.doers.get_or_init(find);
        match code.kind() {
            Kind::Function { .. } => doers().functions.contains(&code.place),
            _ => is_it(code) || code.is_call() && doers().do_it_in(code),
        }
    }
}

/// The functions of the project that always do something.
#[derive(Default)]
pub(crate) struct Doers {
    /// Before they end well.
    functions: HashSet<Place>,
    /// On every way, also before an error. It is empty if a call only counts when somebody looks at
    /// its error.
    even_before_an_error: HashSet<Place>,
}

impl Doers {
    fn find<'a>(
        run: &'a RuleRun<'a>,
        wanted: impl Fn(Code<'a>) -> bool,
        also_if_it_fails: bool,
    ) -> Self {
        let mut doers = Doers::default();
        // We already know about the functions that this one calls.
        for function in functions_leading_to(run, &wanted) {
            let is_it = |code: Code<'a>| wanted(code) || code.is_call() && doers.do_it_in(code);
            let exits = function.exits_without(is_it);
            if exits.iter().all(Exit::is_error) {
                doers.functions.insert(function.place);
            }
            if also_if_it_fails && exits.iter().all(|exit| exit.kind == ExitKind::Panic) {
                doers.even_before_an_error.insert(function.place);
            }
        }
        doers
    }

    /// Whether this call always gets to it. If nobody looks at the error, the code goes on after one
    /// that came before it.
    fn do_it_in(&self, call: Code<'_>) -> bool {
        call.only_goes_to(match call.is_error_ignored() {
            true => &self.even_before_an_error,
            false => &self.functions,
        })
    }
}

/// Every function of the project that can end up doing something wanted. One that calls another
/// comes after that, unless they call each other.
pub(crate) fn functions_leading_to<'a>(
    run: &'a RuleRun<'a>,
    wanted: impl Fn(Code<'a>) -> bool,
) -> Vec<Code<'a>> {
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
        .filter(|&place| matches!(at(place).kind(), Kind::Function { .. }))
        .collect();
    let all = functions.iter().flat_map(|&function| at(function).inside());
    let found = all.filter(|&code| wanted(code)).map(|code| code.place);
    let leads = calls.leading_to(project, found, walk);
    let leads: HashSet<Place> = leads.functions().collect();
    functions.retain(|place| leads.contains(place));
    functions.into_iter().map(at).collect()
}
