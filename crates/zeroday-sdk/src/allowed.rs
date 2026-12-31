//! Whether some code only runs if a check said yes, or if a call went well.

mod facts;
mod goal;
mod proof;
mod yes;

use std::collections::HashSet;

use zeroday_ast::Place;

use crate::always::functions_leading_to;
use crate::{Code, ProjectCx, RuleRun};

use goal::{Goal, Says};
use proof::{Question, is_proven};
use yes::enough_of;
pub(crate) use yes::{has_answer_in_field, shape_of};

/// What a call has to give.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Wanted {
    /// A `true`, or an `Ok` without a `false` in it.
    Yes,
    /// Anything but an `Err` or a `None`.
    NoError,
}

impl<'a> Code<'a> {
    /// Whether this only runs after a call with this name said yes. The code has to look at the
    /// answer, as in `if may_delete(user)`, `may_delete(user).await?`,
    /// `if let Err(error) = may_delete(user) { return; }` and
    /// `let allowed = may_delete(user)?; if !allowed { return; }`.
    ///
    /// Yes is `true`, `Ok` or `Some`, and `Ok(true)` if there is a `bool` in it. So
    /// `may_delete(user)?` alone is not enough for a `Result<bool, Error>`.
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every `delete` that also runs if `may_delete` says no, or if nobody asks it.
    /// fn not_allowed<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut deletes = cx.calls("crate::db::delete");
    ///     deletes.retain(|delete| !delete.is_allowed_by("crate::auth::may_delete"));
    ///     deletes
    /// }
    /// ```
    ///
    /// The check can also be in a helper, if that says yes only if the check did. A check in each
    /// caller does not count, because a new caller can forget it. If callers have to do it, use
    /// this in [`Walk::stop_at`](crate::Walk::stop_at) to get the ways that nobody checked:
    ///
    /// ```
    /// use zeroday_sdk::{Findings, ProjectCx};
    ///
    /// fn check_project(cx: &ProjectCx, out: &mut Findings) {
    ///     let walk = cx.walk().stop_at(|code| code.is_allowed_by("crate::auth::may_delete"));
    ///     for delete in cx.calls("crate::db::delete") {
    ///         for way in walk.up_from(delete, |code| code.is_public()) {
    ///             out.report_route(&way, "nobody asks may_delete");
    ///         }
    ///     }
    /// }
    /// ```
    ///
    /// It says no if it does not know. That is also so for `let x = lib::check(user)?` if nobody
    /// knows the type of `x`. It could be a `false`. If there is an enum of yours in the `Ok`, or
    /// something like `(bool, String)`, there is no yes at all, as it could be a `Denied`.
    ///
    /// But it does not look into the fields of a struct, or into types of a library. So
    /// `let verdict = check(user)?` is a yes for a `Result<Verdict, Error>`, also if it has a field
    /// `allowed`.
    ///
    /// This does not compare what the check was asked about, so `may_delete(other)` counts too.
    /// For the owner of something, see [`ProjectCx::compared_with`]. To only see whether a call
    /// ran, whatever it said, use [`Code::is_always_after`]. Names work like in
    /// [`Code::always_calls`]. For more than a name, use [`ProjectCx::checks`].
    ///
    /// # Panics
    ///
    /// If nothing can have this name.
    pub fn is_allowed_by(self, name: &str) -> bool {
        self.run.check_name("is_allowed_by", name);
        self.is_after(name, Wanted::Yes)
    }

    /// Whether this only runs after a call with this name gave no error, as in `save()?`,
    /// `if save().is_ok()`, `save().unwrap()` and `if let Err(error) = save() { return; }`. What is
    /// in the `Ok` does not matter, so `let is_new = save()?` is enough too. For that, see
    /// [`Code::is_allowed_by`].
    ///
    /// ```
    /// use zeroday_sdk::{Code, FileCx};
    ///
    /// /// Every change of the cache that also happens if the database gave an error.
    /// fn too_early<'a>(cx: &FileCx<'a>) -> Vec<Code<'a>> {
    ///     let mut changes = cx.calls("crate::cache::put");
    ///     changes.retain(|change| !change.is_after_success_of("crate::db::save"));
    ///     changes
    /// }
    /// ```
    ///
    /// A `None` counts as an error, and so does a `false` from a call that gives a `bool`. The call
    /// can also be in a helper that only goes well if the call did. It says no if it does not know,
    /// and for a call that cannot fail. [`Code::is_always_after`] is for these.
    ///
    /// Names work like in [`Code::always_calls`]. For more than a name, use
    /// [`ProjectCx::successes`]. For code that only runs after an error, see
    /// [`Code::failed_before`].
    ///
    /// # Panics
    ///
    /// If nothing can have this name.
    pub fn is_after_success_of(self, name: &str) -> bool {
        self.run.check_name("is_after_success_of", name);
        self.is_after(name, Wanted::NoError)
    }

    fn is_after(self, name: &str, wanted: Wanted) -> bool {
        let is_check = |code: Code<'a>| {
            code.is_call() && (code.has_single_name(name) || code.is_surely_named(name))
        };
        let find = || Helpers::find(self.run, &is_check, wanted);
        let helpers = self.sources().helpers_for(name, wanted, find);
        helpers.get().is_some_and(|helpers| {
            let question = Question {
                is_check: &is_check,
                wanted,
                helpers,
            };
            is_proven(Goal::Runs(self), &question)
        })
    }
}

/// Checks that have to allow something, from [`ProjectCx::checks`], or calls that have to go well,
/// from [`ProjectCx::successes`].
pub struct Checks<'a, 's> {
    wanted: Wanted,
    is_check: Box<dyn Fn(Code<'a>) -> bool + 's>,
    helpers: Helpers,
}

impl<'a> ProjectCx<'a> {
    /// This is [`Code::is_allowed_by`] for more than a name, such as one of several checks, a
    /// check with a certain input, or a field:
    ///
    /// ```
    /// use zeroday_sdk::{Findings, ProjectCx};
    ///
    /// /// Only an admin, or somebody with the right to it, can delete something.
    /// fn check_project(cx: &ProjectCx, out: &mut Findings) {
    ///     let checks = cx.checks(|code| {
    ///         code.is_surely_named("crate::User::is_admin")
    ///             || code.is_surely_named("crate::auth::may_delete")
    ///     });
    ///     for delete in cx.calls("crate::db::delete") {
    ///         if !checks.allow(delete) {
    ///             out.report(delete, "check the permission first");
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
    pub fn checks<'s>(self, is_check: impl Fn(Code<'a>) -> bool + 's) -> Checks<'a, 's> {
        self.assert_whole("checks");
        Checks {
            wanted: Wanted::Yes,
            helpers: Helpers::find(self.run, &is_check, Wanted::Yes),
            is_check: Box::new(is_check),
        }
    }

    /// This is [`Code::is_after_success_of`] for more than a name:
    ///
    /// ```
    /// use zeroday_sdk::{Findings, ProjectCx};
    ///
    /// /// The cache only gets what a database has.
    /// fn check_project(cx: &ProjectCx, out: &mut Findings) {
    ///     let saved = cx.successes(|code| code.is_from("sqlx") && code.name() == "execute");
    ///     for change in cx.calls("crate::cache::put") {
    ///         if !saved.allow(change) {
    ///             out.report(change, "this also runs if the database said no");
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
    pub fn successes<'s>(self, is_call: impl Fn(Code<'a>) -> bool + 's) -> Checks<'a, 's> {
        self.assert_whole("successes");
        Checks {
            wanted: Wanted::NoError,
            helpers: Helpers::find(self.run, &is_call, Wanted::NoError),
            is_check: Box::new(is_call),
        }
    }
}

impl<'a> Checks<'a, '_> {
    /// Whether some code only runs if one of these checks said yes, or if one of these calls went
    /// well.
    pub fn allow(&self, code: Code<'a>) -> bool {
        let question = Question {
            is_check: &self.is_check,
            wanted: self.wanted,
            helpers: &self.helpers,
        };
        is_proven(Goal::Runs(code), &question)
    }
}

/// The functions of a project that go by what a check says.
#[derive(Default)]
pub(crate) struct Helpers {
    /// Those that only say yes if a check did, such as `fn may() -> bool { is_admin() && .. }`.
    yes: HashSet<Place>,
    /// Those that only say no if a check said yes, such as `fn is_guest() -> bool { !is_admin() }`.
    no: HashSet<Place>,
}

impl Helpers {
    fn find<'a>(run: &'a RuleRun<'a>, is_check: &dyn Fn(Code<'a>) -> bool, wanted: Wanted) -> Self {
        let is_only_so = |function: Code<'a>, says: Says, helpers: &Helpers| {
            let question = Question {
                is_check,
                wanted,
                helpers,
            };
            is_proven(Goal::Gives(function, says), &question)
        };
        let mut helpers = Helpers::default();
        // A function comes after those that it calls, so we already know about them.
        for function in functions_leading_to(run, is_check) {
            let Some(yes) = enough_of(function, wanted) else {
                continue;
            };
            if is_only_so(function, yes, &helpers) {
                helpers.yes.insert(function.place);
            }
            if let Some(no) = yes.opposite()
                && is_only_so(function, no, &helpers)
            {
                helpers.no.insert(function.place);
            }
        }
        helpers
    }
}
