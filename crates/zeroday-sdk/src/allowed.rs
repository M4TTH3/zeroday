//! Whether some code only runs if a check said yes.

mod facts;
mod proof;

use std::collections::HashSet;

use zeroday_ast::{ExitKind, Place};

use crate::always::functions_leading_to;
use crate::{Code, Kind, ProjectCx, RuleRun};

use proof::{Goal, Says, is_proven};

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
    /// knows the type of `x`, as it could be a `false`.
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
        let is_check = |code: Code<'a>| {
            code.is_any_call() && (code.has_single_name(name) || code.is_surely_named(name))
        };
        let find = || Helpers::find(self.run, &is_check);
        let helpers = self.sources().helpers_for(name, find);
        helpers
            .get()
            .is_some_and(|helpers| is_proven(Goal::Runs(self), &is_check, helpers))
    }
}

/// Checks that have to allow something, from [`ProjectCx::checks`].
pub struct Checks<'a, 's> {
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
            helpers: Helpers::find(self.run, &is_check),
            is_check: Box::new(is_check),
        }
    }
}

impl<'a> Checks<'a, '_> {
    /// Whether some code only runs if one of these checks said yes.
    pub fn allow(&self, code: Code<'a>) -> bool {
        is_proven(Goal::Runs(code), &self.is_check, &self.helpers)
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
    fn find<'a>(run: &'a RuleRun<'a>, is_check: &dyn Fn(Code<'a>) -> bool) -> Self {
        let mut helpers = Helpers::default();
        // A function comes after those that it calls, so we already know about them.
        for function in functions_leading_to(run, is_check) {
            let Some(yes) = Says::yes_of(function) else {
                continue;
            };
            if says_only_after(function, yes, is_check, &helpers) {
                helpers.yes.insert(function.place);
            }
            if let Some(no) = yes.opposite()
                && says_only_after(function, no, is_check, &helpers)
            {
                helpers.no.insert(function.place);
            }
        }
        helpers
    }
}

/// Whether a function only gives such an answer if a check said yes.
fn says_only_after<'a>(
    function: Code<'a>,
    says: Says,
    is_check: &dyn Fn(Code<'a>) -> bool,
    helpers: &Helpers,
) -> bool {
    let exits = function.exits_without(|_| false);
    exits.into_iter().all(|exit| match exit.kind {
        ExitKind::Panic => true,
        // This gives an `Err` or a `None`.
        ExitKind::Error => says.is_good(),
        ExitKind::End | ExitKind::Return => {
            let value = match *exit.code.kind() {
                Kind::Return { value } => value.map(|value| exit.code.at(value)),
                _ => Some(exit.code),
            };
            value.is_some_and(|value| is_proven(Goal::Exit(value, says), is_check, helpers))
        }
        _ => false,
    })
}
