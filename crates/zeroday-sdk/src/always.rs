//! Finds out which functions always do something, on every way through them.

use std::collections::HashSet;

use zeroday_ast::{Certainty, ExitKind, Guess, Place, Walk};

use crate::{Code, Kind, ProjectCx, RuleRun};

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
    /// stops too. But if nobody looks at the `Result`, as in `check();` or `let _ = check();`, the
    /// code goes on after an error, so the answer is no. If a call can go to several functions,
    /// all of them have to do it.
    ///
    /// Names work like in [`Code::is_surely_named`]. Only a single name such as `commit` also fits
    /// every method called that. So write `crate::auth::check` for your own function, or somebody
    /// else's `check` counts too. For more than a name, use [`ProjectCx::always`].
    ///
    /// # Panics
    ///
    /// If nothing can have this name.
    pub fn always_calls(self, name: &str) -> bool {
        let is_function = matches!(self.kind(), Kind::Function { .. });
        if !is_function && !self.is_any_call() {
            return false;
        }
        self.run.check_name("always_calls", name);
        if self.is_sure_call_to(name) {
            return true;
        }
        let find = || functions_that_always(self.run, |code| code.is_sure_call_to(name));
        let always = self.sources().always_calling(name, find);
        always.get().is_some_and(|always| match is_function {
            true => always.contains(&self.place),
            false => self.only_goes_to(always),
        })
    }

    /// Like [`Code::is_call_to`], for a name that makes code safe.
    fn is_sure_call_to(self, name: &str) -> bool {
        self.is_any_call()
            && (self.has_single_name(name) || self.is_surely_named(name))
            && !self.is_error_ignored()
    }

    /// Whether the code goes on if this call gives an error, because nobody looks at that.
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
                Kind::Await { .. } => at = parent,
                // `check().ok();`
                Kind::MethodCall { receiver, .. }
                    if receiver == at.place.node && parent.name() == "ok" =>
                {
                    is_sure = true;
                    at = parent;
                }
                Kind::Block { ref body, .. } => {
                    let is_line = body.contains(&at.place.node);
                    return is_line && (is_sure || is_result(at) == Some(true));
                }
                Kind::Let { pattern, .. }
                | Kind::Assign {
                    target: pattern, ..
                } => return self.at(pattern).text() == "_" && is_result(at) != Some(false),
                _ => return false,
            }
        }
        false
    }

    /// Whether this only goes to these functions, and somebody looks at the error.
    fn only_goes_to(self, functions: &HashSet<Place>) -> bool {
        if self.is_error_ignored() {
            return false;
        }
        let targets = self.possible_bodies().unwrap_or_default();
        let mut targets = targets.iter();
        let is_one = |target: &Code| functions.contains(&target.place);
        targets.next().is_some_and(is_one) && targets.all(is_one)
    }
}

/// Which code always does something, from [`ProjectCx::always`].
pub struct Always<'a, 's> {
    wanted: Box<dyn Fn(Code<'a>) -> bool + 's>,
    functions: HashSet<Place>,
}

impl<'a> ProjectCx<'a> {
    /// Finds out which functions of the project always do something that `wanted` accepts before
    /// they end well. This is [`Code::always_calls`] for more than a name:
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
    /// This reads the whole project once, so do not call it for each function.
    ///
    /// # Panics
    ///
    /// For [`FileCx::project`](crate::FileCx::project), since that would read the whole project
    /// for each file.
    pub fn always<'s>(self, wanted: impl Fn(Code<'a>) -> bool + 's) -> Always<'a, 's> {
        self.assert_whole("always");
        Always {
            functions: functions_that_always(self.run, &wanted),
            wanted: Box::new(wanted),
        }
    }
}

impl<'a> Always<'a, '_> {
    /// Whether this is something wanted, a call of a function that always does it, or such a
    /// function itself. So it also fits into [`Code::is_always_after`] and
    /// [`Code::exits_without`].
    pub fn done_by(&self, code: Code<'a>) -> bool {
        match code.kind() {
            Kind::Function { .. } => self.functions.contains(&code.place),
            _ => (self.wanted)(code) || code.is_any_call() && code.only_goes_to(&self.functions),
        }
    }
}

/// Every function of the project that always does something wanted.
fn functions_that_always<'a>(
    run: &'a RuleRun<'a>,
    wanted: impl Fn(Code<'a>) -> bool,
) -> HashSet<Place> {
    let at = |place: Place| Code::new(run, place);
    let project = run.sources.project();
    let calls = project.calls();
    let walk = Walk {
        stop: None,
        least: Certainty::OneOfFew,
        with_tests: true,
    };
    let functions: Vec<Place> = calls
        .in_order(|_| Guess::Any)
        .into_iter()
        .flatten()
        .filter(|&place| matches!(at(place).kind(), Kind::Function { .. }))
        .collect();
    let all = functions.iter().flat_map(|&function| at(function).inside());
    let found = all.filter(|&code| wanted(code)).map(|code| code.place);
    let leads = calls.leading_to(project, found, walk);
    let leads: HashSet<Place> = leads.functions().collect();
    let mut always = HashSet::new();
    // A function comes after those that it calls, so we already know about them.
    for function in functions.into_iter().filter(|place| leads.contains(place)) {
        let is_it =
            |code: Code<'a>| wanted(code) || code.is_any_call() && code.only_goes_to(&always);
        let exits = at(function).exits_without(is_it);
        let is_bad = |kind| matches!(kind, ExitKind::Error | ExitKind::Panic);
        if exits.iter().all(|exit| is_bad(exit.kind)) {
            always.insert(function);
        }
    }
    always
}
